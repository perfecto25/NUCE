//! Font system. On a worker thread it loads the bundled codicon font, the configured fonts and
//! the platform default families (found by a targeted lookup, never by enumerating installed
//! fonts; the bundled Droid Sans Mono is the last resort). Enumerating all system fonts happens
//! only lazily, also off the UI thread, when a glyph is missing from every loaded font.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cosmic_text::{
    Attrs, Buffer, CacheKey, CacheKeyFlags, Family, FamilyOwned, FontSystem, LayoutGlyph, Metrics,
    Shaping, Style, SwashCache, Weight, fontdb,
};

use crate::codicon;
use crate::lookup;
use crate::scene::SpanStyle;

/// Called from a worker thread when lazily discovered fonts are ready (request a redraw).
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// The bundled last-resort font (Apache-2.0; license text in `assets/`, attribution in NOTICE).
pub const BUNDLED_DEFAULT_FONT: &[u8] = include_bytes!("../assets/DroidSansMono.ttf");
/// Family name of [`BUNDLED_DEFAULT_FONT`].
pub const BUNDLED_DEFAULT_FAMILY: &str = "Droid Sans Mono";

/// Where a configured font comes from.
#[derive(Debug, Clone)]
pub enum FontSource {
    /// Font file bytes (a `.ttf`/`.otf`/`.ttc`).
    Data(Arc<Vec<u8>>),
    /// A font file on disk.
    Path(PathBuf),
}

/// Where lazily-discovered fallback fonts come from.
#[derive(Debug, Clone, Default)]
pub enum SystemFallback {
    /// Never look at system fonts (used by the golden tests).
    Disabled,
    /// Scan the platform's system font directories on first need.
    #[default]
    Platform,
    /// Scan one directory on first need (stands in for the system in tests).
    Dir(PathBuf),
}

/// Ordered default family lists, resolved by targeted platform lookup.
#[derive(Debug, Clone)]
pub struct FontDefaults {
    /// Editor font families (VS Code `editor.fontFamily` default).
    pub monospace: Vec<String>,
    /// Workbench UI font families.
    pub ui: Vec<String>,
}

impl FontDefaults {
    /// VS Code's per-platform defaults.
    pub fn platform() -> Self {
        let list = |names: &[&str]| names.iter().map(|s| (*s).to_owned()).collect();
        if cfg!(target_os = "macos") {
            Self {
                monospace: list(&["Menlo", "Monaco", "Courier New"]),
                ui: list(&["system-ui"]),
            }
        } else if cfg!(windows) {
            Self {
                monospace: list(&["Consolas", "Courier New"]),
                ui: list(&["Segoe WPC", "Segoe UI"]),
            }
        } else {
            Self {
                monospace: list(&["Droid Sans Mono", "monospace"]),
                ui: list(&["system-ui", "Ubuntu", "Droid Sans", "sans-serif"]),
            }
        }
    }
}

/// Fonts to load at startup.
#[derive(Debug, Clone)]
pub struct FontConfig {
    /// Fonts of explicitly configured families, loaded up front.
    pub sources: Vec<FontSource>,
    /// Platform defaults to resolve (`None`: do not look anything up, e.g. in golden tests).
    pub defaults: Option<FontDefaults>,
    /// Family used for the generic `"sans-serif"` when `defaults` is `None`.
    pub sans_family: String,
    /// Family used for the generic `"monospace"` when `defaults` is `None`.
    pub monospace_family: String,
    pub system_fallback: SystemFallback,
}

impl Default for FontConfig {
    fn default() -> Self {
        Self {
            sources: Vec::new(),
            defaults: Some(FontDefaults::platform()),
            sans_family: "Noto Sans".to_owned(),
            monospace_family: "Noto Sans Mono".to_owned(),
            system_fallback: SystemFallback::Platform,
        }
    }
}

/// Where a default font came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontOrigin {
    /// Found by the platform font service and loaded from this file.
    Installed { family: String, path: PathBuf },
    /// The bundled Droid Sans Mono.
    Bundled,
    /// No default was requested (explicit configuration only).
    Unresolved,
}

/// How the default monospace and UI fonts were resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDefaults {
    pub monospace: FontOrigin,
    pub ui: FontOrigin,
}

struct Loaded {
    system: FontSystem,
    defaults: ResolvedDefaults,
    took: Duration,
}

fn load_installed(db: &mut fontdb::Database, hit: &lookup::Hit) -> Option<String> {
    let ids = db.load_font_source(fontdb::Source::File(hit.path.clone()));
    // Pick the face inside a collection: by PostScript name when the platform gave one,
    // otherwise by index.
    let by_name = hit.postscript.as_deref().and_then(|ps| {
        ids.iter()
            .find(|id| db.face(**id).is_some_and(|f| f.post_script_name == ps))
    });
    let id = by_name
        .or_else(|| ids.get(hit.index as usize))
        .or_else(|| ids.first())?;
    db.face(*id)?.families.first().map(|(n, _)| n.clone())
}

fn resolve_default(
    db: &mut fontdb::Database,
    families: &[String],
    bundled_loaded: &mut bool,
    loaded_paths: &mut Vec<(PathBuf, String)>,
) -> (FontOrigin, String) {
    if let Some(hit) = lookup::lookup(families) {
        if let Some((_, family)) = loaded_paths.iter().find(|(p, _)| *p == hit.path) {
            return (
                FontOrigin::Installed {
                    family: family.clone(),
                    path: hit.path,
                },
                family.clone(),
            );
        }
        if let Some(family) = load_installed(db, &hit) {
            loaded_paths.push((hit.path.clone(), family.clone()));
            return (
                FontOrigin::Installed {
                    family: family.clone(),
                    path: hit.path,
                },
                family,
            );
        }
    }
    if !*bundled_loaded {
        db.load_font_source(fontdb::Source::Binary(Arc::new(BUNDLED_DEFAULT_FONT)));
        *bundled_loaded = true;
    }
    (FontOrigin::Bundled, BUNDLED_DEFAULT_FAMILY.to_owned())
}

/// The font system being built on a worker thread.
pub struct FontLoader {
    handle: JoinHandle<Loaded>,
    config: FontConfig,
}

impl FontLoader {
    /// Start loading fonts on a worker thread.
    pub fn spawn(config: FontConfig) -> Self {
        let worker_config = config.clone();
        let handle = thread::Builder::new()
            .name("nuce-fonts".to_owned())
            .spawn(move || {
                let start = Instant::now();
                let mut db = fontdb::Database::new();
                // Static data is shared, not copied to the heap.
                db.load_font_source(fontdb::Source::Binary(Arc::new(codicon::FONT_DATA)));
                for source in &worker_config.sources {
                    match source {
                        FontSource::Data(data) => db.load_font_data(data.as_ref().clone()),
                        FontSource::Path(path) => {
                            if let Err(e) = db.load_font_file(path) {
                                eprintln!("nuce: cannot load font {}: {e}", path.display());
                            }
                        }
                    }
                }
                let mut defaults = ResolvedDefaults {
                    monospace: FontOrigin::Unresolved,
                    ui: FontOrigin::Unresolved,
                };
                if let Some(wanted) = &worker_config.defaults {
                    let mut bundled = false;
                    let mut loaded = Vec::new();
                    let (mono_origin, mono) =
                        resolve_default(&mut db, &wanted.monospace, &mut bundled, &mut loaded);
                    let (ui_origin, ui) =
                        resolve_default(&mut db, &wanted.ui, &mut bundled, &mut loaded);
                    db.set_monospace_family(mono);
                    db.set_sans_serif_family(ui);
                    defaults = ResolvedDefaults {
                        monospace: mono_origin,
                        ui: ui_origin,
                    };
                } else {
                    db.set_sans_serif_family(worker_config.sans_family.clone());
                    db.set_monospace_family(worker_config.monospace_family.clone());
                }
                let system = FontSystem::new_with_locale_and_db("en-US".to_owned(), db);
                Loaded {
                    system,
                    defaults,
                    took: start.elapsed(),
                }
            })
            .expect("spawn font worker");
        Self { handle, config }
    }

    /// Wait for the worker. Done lazily, right before the first text draw.
    pub fn join(self, waker: Option<Waker>) -> Fonts {
        let loaded = self.handle.join().expect("font worker panicked");
        Fonts {
            system: loaded.system,
            swash: SwashCache::new(),
            config: self.config,
            discovery: Discovery::Idle,
            enumerated: false,
            waker,
            init_time: loaded.took,
            defaults: loaded.defaults,
            shape_cache: ShapeCache::default(),
            styled_cache: StyledCache::default(),
        }
    }
}

enum Discovery {
    Idle,
    Running(Receiver<FontSystem>),
    Done,
}

/// One shaped line: glyphs in physical pixels relative to the line origin.
#[derive(Debug)]
pub struct ShapedLine {
    /// Baseline offset from the first line's baseline.
    pub baseline: f32,
    pub glyphs: Vec<LayoutGlyph>,
}

#[derive(Debug, Default)]
pub struct Shaped {
    pub lines: Vec<ShapedLine>,
}

/// A shaped glyph as reported by [`Fonts::shape_info`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlyphInfo {
    pub glyph_id: u16,
    /// Family of the font that provided the glyph.
    pub family: String,
}

/// One shaped glyph cluster as reported by [`Fonts::shape_clusters`]: the bytes of the text it
/// covers and where it sits, in physical pixels at the shaping size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphCluster {
    /// First byte of the text the glyph covers.
    pub start: usize,
    /// One past the last byte of the text the glyph covers.
    pub end: usize,
    /// Left edge relative to the line origin.
    pub x: f32,
    /// Advance width.
    pub w: f32,
}

type ByText = HashMap<Box<str>, Arc<Shaped>>;

/// size bits -> family -> text -> shaped line. Nested so lookups borrow `&str` (no allocation).
#[derive(Default)]
struct ShapeCache {
    map: HashMap<u32, HashMap<Box<str>, ByText>>,
    len: usize,
}

impl ShapeCache {
    const MAX: usize = 1024;

    fn get(&self, text: &str, family: &str, bits: u32) -> Option<Arc<Shaped>> {
        self.map.get(&bits)?.get(family)?.get(text).cloned()
    }

    fn insert(&mut self, text: &str, family: &str, bits: u32, shaped: Arc<Shaped>) {
        if self.len >= Self::MAX {
            self.clear();
        }
        self.map
            .entry(bits)
            .or_default()
            .entry(family.into())
            .or_default()
            .insert(text.into(), shaped);
        self.len += 1;
    }

    fn clear(&mut self) {
        self.map.clear();
        self.len = 0;
    }
}

/// A maximal byte range of a styled run that is shaped with one face request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct FaceRun {
    pub start: usize,
    pub end: usize,
    pub bold: bool,
    pub italic: bool,
}

type StyledEntries = Vec<(Box<[FaceRun]>, Arc<Shaped>)>;
type StyledByText = HashMap<Box<str>, StyledEntries>;

/// Shaped styled runs: size bits -> family -> text -> entries per face-run list. Nested so that
/// lookups borrow `&str` and `&[FaceRun]` (no allocation). Colors and decorations are not part
/// of the key: they do not change glyph positions, only bold and italic do.
#[derive(Default)]
struct StyledCache {
    map: HashMap<u32, HashMap<Box<str>, StyledByText>>,
    len: usize,
}

impl StyledCache {
    const MAX: usize = 256;

    fn get(&self, text: &str, family: &str, bits: u32, faces: &[FaceRun]) -> Option<Arc<Shaped>> {
        let entries = self.map.get(&bits)?.get(family)?.get(text)?;
        entries
            .iter()
            .find(|(f, _)| **f == *faces)
            .map(|(_, shaped)| shaped.clone())
    }

    fn insert(&mut self, text: &str, family: &str, bits: u32, faces: &[FaceRun], s: Arc<Shaped>) {
        if self.len >= Self::MAX {
            self.clear();
        }
        self.map
            .entry(bits)
            .or_default()
            .entry(family.into())
            .or_default()
            .entry(text.into())
            .or_default()
            .push((faces.into(), s));
        self.len += 1;
    }

    fn clear(&mut self) {
        self.map.clear();
        self.len = 0;
    }
}

/// Face runs of `text` (covering all of it, gaps are regular) for the given spans, merged where
/// adjacent runs request the same face. Empty when every byte is regular.
pub(crate) fn face_runs(text: &str, spans: &[(Range<usize>, SpanStyle)]) -> Vec<FaceRun> {
    let mut out = Vec::new();
    face_runs_into(text, spans, &mut out);
    out
}

/// [`face_runs`] into a reusable buffer (cleared first).
pub(crate) fn face_runs_into(
    text: &str,
    spans: &[(Range<usize>, SpanStyle)],
    runs: &mut Vec<FaceRun>,
) {
    runs.clear();
    if spans.iter().all(|(_, s)| !s.bold && !s.italic) {
        return;
    }
    let len = text.len();
    let mut push = |start: usize, end: usize, bold: bool, italic: bool| {
        if start >= end {
            return;
        }
        if let Some(last) = runs.last_mut()
            && last.end == start
            && last.bold == bold
            && last.italic == italic
        {
            last.end = end;
        } else {
            runs.push(FaceRun {
                start,
                end,
                bold,
                italic,
            });
        }
    };
    let mut pos = 0;
    for (range, style) in spans {
        let start = range.start.max(pos).min(len);
        let end = range.end.min(len);
        if end <= start {
            continue;
        }
        push(pos, start, false, false);
        push(start, end, style.bold, style.italic);
        pos = end;
    }
    push(pos, len, false, false);
    // Snap every edge back to the previous char boundary (so neighbours keep sharing their
    // edge and slicing never panics), then drop runs that became empty.
    let floor = |mut i: usize| {
        while !text.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    for r in runs.iter_mut() {
        r.start = floor(r.start);
        r.end = floor(r.end);
    }
    runs.retain(|r| r.start < r.end);
}

/// Underline and strikethrough geometry of one face at one size, in physical pixels measured
/// upward from the baseline.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DecorationMetrics {
    /// Top of the underline stroke.
    pub underline_top: f32,
    /// Stroke thickness (not yet clamped to a device pixel).
    pub thickness: f32,
    pub x_height: f32,
}

/// The font system plus rasterizer, shaping cache and fallback discovery state.
pub struct Fonts {
    pub(crate) system: FontSystem,
    pub(crate) swash: SwashCache,
    config: FontConfig,
    discovery: Discovery,
    enumerated: bool,
    waker: Option<Waker>,
    init_time: Duration,
    defaults: ResolvedDefaults,
    shape_cache: ShapeCache,
    styled_cache: StyledCache,
}

impl Fonts {
    /// How long the worker took to build the font system.
    pub fn init_time(&self) -> Duration {
        self.init_time
    }

    /// How the default monospace and UI fonts were resolved.
    pub fn defaults(&self) -> &ResolvedDefaults {
        &self.defaults
    }

    /// Number of loaded font faces.
    pub fn face_count(&self) -> usize {
        self.system.db().faces().count()
    }

    /// Whether lazy system fallback discovery has been started.
    pub fn discovery_started(&self) -> bool {
        !matches!(self.discovery, Discovery::Idle)
    }

    /// Whether a scan of all system fonts has been started (it only ever happens lazily, on the
    /// first glyph missing from every loaded font).
    pub fn full_enumeration_happened(&self) -> bool {
        self.enumerated
    }

    /// Whether discovery is currently running on the worker.
    pub(crate) fn discovery_running(&self) -> bool {
        matches!(self.discovery, Discovery::Running(_))
    }

    fn owned_family(family: &str) -> FamilyOwned {
        FamilyOwned::new(match family {
            "monospace" => Family::Monospace,
            "sans-serif" => Family::SansSerif,
            name => Family::Name(name),
        })
    }

    /// Shape one line of text at `px` physical pixels. Results are cached.
    pub(crate) fn shape(&mut self, text: &str, family: &str, px: f32) -> Arc<Shaped> {
        self.shape_faces(text, family, px, &[])
    }

    /// Shape one line with per-range faces (`faces` empty: all regular). The whole line is shaped
    /// once, so only face changes can affect glyph positions.
    pub(crate) fn shape_faces(
        &mut self,
        text: &str,
        family: &str,
        px: f32,
        faces: &[FaceRun],
    ) -> Arc<Shaped> {
        self.poll_discovery();
        let bits = px.to_bits();
        let hit = if faces.is_empty() {
            self.shape_cache.get(text, family, bits)
        } else {
            self.styled_cache.get(text, family, bits, faces)
        };
        if let Some(hit) = hit {
            return hit;
        }
        let shaped = Arc::new(self.shape_uncached(text, family, px, faces));
        let missing = !text.is_empty()
            && shaped
                .lines
                .iter()
                .flat_map(|l| &l.glyphs)
                .any(|g| g.glyph_id == 0);
        if missing {
            self.start_discovery();
        }
        // While discovery is pending the result is provisional: do not cache it.
        if !(missing && self.discovery_running()) {
            if faces.is_empty() {
                self.shape_cache.insert(text, family, bits, shaped.clone());
            } else {
                self.styled_cache
                    .insert(text, family, bits, faces, shaped.clone());
            }
        }
        shaped
    }

    fn shape_uncached(&mut self, text: &str, family: &str, px: f32, faces: &[FaceRun]) -> Shaped {
        let shaped = self.shape_once(text, family, px, faces);
        // A bold-only run must not land on an italic face (the family may have Bold Italic but
        // no Bold, and weight outranks style when matching): reshape those runs as regular.
        if !faces.iter().any(|f| f.bold && !f.italic) {
            return shaped;
        }
        let mut fixed = faces.to_vec();
        let mut changed = false;
        for g in shaped.lines.iter().flat_map(|l| &l.glyphs) {
            let slanted = self
                .system
                .db()
                .face(g.font_id)
                .is_some_and(|f| f.style != fontdb::Style::Normal);
            if !slanted {
                continue;
            }
            if let Some(run) = fixed
                .iter_mut()
                .find(|r| r.bold && !r.italic && (r.start..r.end).contains(&g.start))
            {
                run.bold = false;
                changed = true;
            }
        }
        if changed {
            self.shape_once(text, family, px, &fixed)
        } else {
            shaped
        }
    }

    fn shape_once(&mut self, text: &str, family: &str, px: f32, faces: &[FaceRun]) -> Shaped {
        let metrics = Metrics::new(px, (px * 1.3).ceil());
        let mut buffer = Buffer::new(&mut self.system, metrics);
        buffer.set_size(None, None);
        let family = Self::owned_family(family);
        let attrs = Attrs::new().family(family.as_family());
        if faces.is_empty() {
            buffer.set_text(text, &attrs, Shaping::Advanced, None);
        } else {
            let segments = faces.iter().map(|f| {
                let mut a = attrs.clone();
                if f.bold {
                    a = a.weight(Weight::BOLD);
                }
                if f.italic {
                    a = a.style(Style::Italic);
                }
                (&text[f.start..f.end], a)
            });
            buffer.set_rich_text(segments, &attrs, Shaping::Advanced, None);
        }
        buffer.shape_until_scroll(&mut self.system, false);
        let mut lines = Vec::new();
        let mut first_y = None;
        for run in buffer.layout_runs() {
            let first = *first_y.get_or_insert(run.line_y);
            // A missing italic face draws the regular face: cosmic-text would skew it.
            let mut glyphs = run.glyphs.to_vec();
            for g in &mut glyphs {
                g.cache_key_flags.remove(CacheKeyFlags::FAKE_ITALIC);
            }
            lines.push(ShapedLine {
                baseline: run.line_y - first,
                glyphs,
            });
        }
        Shaped { lines }
    }

    /// Like [`Fonts::shape_clusters`] for a run with per-byte-range styles. The run is shaped
    /// once; only `bold` and `italic` can change cluster positions (when those faces have
    /// different advances), never the colors or decorations.
    pub fn shape_clusters_styled(
        &mut self,
        text: &str,
        family: &str,
        size: f32,
        spans: &[(Range<usize>, SpanStyle)],
    ) -> Vec<GlyphCluster> {
        let faces = face_runs(text, spans);
        let shaped = self.shape_faces(text, family, size, &faces);
        shaped
            .lines
            .iter()
            .flat_map(|l| &l.glyphs)
            .map(|g| GlyphCluster {
                start: g.start,
                end: g.end,
                x: g.x,
                w: g.w,
            })
            .collect()
    }

    /// Underline/strikethrough geometry of the face that provided `glyph`, at `px` physical
    /// pixels. Missing metrics fall back to fractions of the size.
    pub(crate) fn decoration_metrics(&mut self, glyph: &LayoutGlyph, px: f32) -> DecorationMetrics {
        let fallback = DecorationMetrics {
            underline_top: -px * 0.1,
            thickness: px * 0.05,
            x_height: px * 0.5,
        };
        let Some(font) = self.system.get_font(glyph.font_id, glyph.font_weight) else {
            return fallback;
        };
        let m = font.as_swash().metrics(&[]);
        if m.units_per_em == 0 {
            return fallback;
        }
        let m = m.scale(px);
        let pick = |v: f32, f: f32| if v.is_finite() && v != 0.0 { v } else { f };
        DecorationMetrics {
            underline_top: if m.underline_offset.is_finite() && m.stroke_size > 0.0 {
                m.underline_offset
            } else {
                fallback.underline_top
            },
            thickness: pick(m.stroke_size, fallback.thickness).abs(),
            x_height: pick(m.x_height, fallback.x_height).abs(),
        }
    }

    /// Per-glyph result of shaping `text`: glyph id and the family that provided the glyph.
    /// Intended for tests and diagnostics.
    pub fn shape_info(&mut self, text: &str, family: &str, size: f32) -> Vec<GlyphInfo> {
        let shaped = self.shape(text, family, size);
        shaped
            .lines
            .iter()
            .flat_map(|l| &l.glyphs)
            .map(|g| GlyphInfo {
                glyph_id: g.glyph_id,
                family: self
                    .system
                    .db()
                    .face(g.font_id)
                    .and_then(|f| f.families.first().map(|(n, _)| n.clone()))
                    .unwrap_or_default(),
            })
            .collect()
    }

    /// Per-glyph byte range, x position and advance (physical pixels at `size`) of `text`, in
    /// visual order. Reuses the shape cache, so it costs nothing after the text was drawn or
    /// measured with the same family and size.
    pub fn shape_clusters(&mut self, text: &str, family: &str, size: f32) -> Vec<GlyphCluster> {
        let shaped = self.shape(text, family, size);
        shaped
            .lines
            .iter()
            .flat_map(|l| &l.glyphs)
            .map(|g| GlyphCluster {
                start: g.start,
                end: g.end,
                x: g.x,
                w: g.w,
            })
            .collect()
    }

    /// Distance (physical pixels at `size`) from the vertical center of a line box to the text
    /// baseline when the font's ascent plus descent is centered in the box, as CSS does. Add it
    /// to the box's center to get the baseline that centers text vertically.
    pub fn baseline_below_center(&mut self, family: &str, size: f32) -> f32 {
        self.poll_discovery();
        let metrics = Metrics::new(size, (size * 1.3).ceil());
        let mut buffer = Buffer::new(&mut self.system, metrics);
        buffer.set_size(None, None);
        let family = Self::owned_family(family);
        let attrs = Attrs::new().family(family.as_family());
        buffer.set_text("x", &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.system, false);
        buffer
            .layout_runs()
            .next()
            .map_or(size * 0.35, |r| r.line_y - r.line_top - r.line_height / 2.0)
    }

    /// Advance width (physical pixels at `size`) of each shaped glyph of `text`, in visual order.
    /// Used to measure font metrics such as the width of `x`.
    pub fn glyph_advances(&mut self, text: &str, family: &str, size: f32) -> Vec<f32> {
        let shaped = self.shape(text, family, size);
        shaped
            .lines
            .iter()
            .flat_map(|l| &l.glyphs)
            .map(|g| g.w)
            .collect()
    }

    /// Rasterize one glyph. The renderer keeps its own atlas cache, so the swash cache is
    /// bypassed to avoid holding every bitmap twice.
    pub(crate) fn raster(&mut self, key: CacheKey) -> Option<cosmic_text::SwashImage> {
        self.swash.get_image_uncached(&mut self.system, key)
    }

    /// Start looking for system fallback fonts on a worker thread, once. The worker also builds
    /// the merged font system, so the UI thread only swaps it in.
    fn start_discovery(&mut self) {
        if !matches!(self.discovery, Discovery::Idle) {
            return;
        }
        let source = self.config.system_fallback.clone();
        if matches!(source, SystemFallback::Disabled) {
            self.discovery = Discovery::Done;
            return;
        }
        self.enumerated = true;
        let (tx, rx) = std::sync::mpsc::channel();
        let waker = self.waker.clone();
        // Existing face ids are preserved by the clone, so cached glyph keys stay valid.
        let mut db = self.system.db().clone();
        let locale = self.system.locale().to_owned();
        thread::Builder::new()
            .name("nuce-font-discovery".to_owned())
            .spawn(move || {
                match source {
                    SystemFallback::Platform => db.load_system_fonts(),
                    SystemFallback::Dir(dir) => db.load_fonts_dir(dir),
                    SystemFallback::Disabled => {}
                }
                let merged = FontSystem::new_with_locale_and_db(locale, db);
                if tx.send(merged).is_ok()
                    && let Some(w) = waker
                {
                    w();
                }
            })
            .expect("spawn font discovery");
        self.discovery = Discovery::Running(rx);
    }

    /// Swap in the merged font system if the worker finished. Returns true when it did.
    pub(crate) fn poll_discovery(&mut self) -> bool {
        let Discovery::Running(rx) = &self.discovery else {
            return false;
        };
        match rx.try_recv() {
            Ok(merged) => {
                self.install(merged);
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                self.discovery = Discovery::Done;
                false
            }
        }
    }

    fn install(&mut self, merged: FontSystem) {
        self.system = merged;
        self.shape_cache.clear();
        self.styled_cache.clear();
        self.discovery = Discovery::Done;
    }

    /// Block until a running discovery finishes (tests only; the UI thread never waits).
    pub fn wait_for_discovery(&mut self) {
        let Discovery::Running(rx) = &self.discovery else {
            return;
        };
        if let Ok(merged) = rx.recv() {
            self.install(merged);
        } else {
            self.discovery = Discovery::Done;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Color;

    #[test]
    fn face_run_edges_inside_a_char_snap_back_without_overlap() {
        let text = "a\u{e9}b"; // bytes: a, 0xC3 0xA9, b
        let bold = SpanStyle {
            bold: true,
            ..SpanStyle::new(Color::TRANSPARENT)
        };
        let plain = SpanStyle::new(Color::TRANSPARENT);
        // The edge at byte 2 is inside the two-byte `é`.
        let runs = face_runs(text, &[(0..2, bold), (2..4, plain)]);
        let face = |start, end, bold| FaceRun {
            start,
            end,
            bold,
            italic: false,
        };
        assert_eq!(runs, vec![face(0, 1, true), face(1, 4, false)]);
        for w in runs.windows(2) {
            assert_eq!(w[0].end, w[1].start);
        }
        // A run that collapses to nothing is dropped.
        let runs = face_runs(text, &[(0..1, plain), (1..2, bold), (2..4, plain)]);
        assert!(runs.iter().all(|r| r.start < r.end));
    }
}
