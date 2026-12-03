//! Window-surface policy: which format to use and how to react to each acquire result.

use crate::error::RenderError;

/// What to do with the result of `Surface::get_current_texture`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Acquire {
    /// A frame was acquired; draw and present it.
    Frame,
    /// The configuration is stale (or a validation error occurred): reconfigure and retry.
    Reconfigure,
    /// The surface was lost: recreate it from the window, reconfigure and retry.
    Recreate,
    /// Transient timeout: skip this frame.
    Timeout,
    /// The window is not visible (minimized, hidden, covered): nothing to present now.
    Occluded,
}

pub(crate) fn classify(result: &wgpu::CurrentSurfaceTexture) -> Acquire {
    use wgpu::CurrentSurfaceTexture as T;
    match result {
        T::Success(_) | T::Suboptimal(_) => Acquire::Frame,
        T::Outdated | T::Validation => Acquire::Reconfigure,
        T::Lost => Acquire::Recreate,
        T::Timeout => Acquire::Timeout,
        T::Occluded => Acquire::Occluded,
    }
}

type Recreate = Box<dyn Fn(&wgpu::Instance) -> Result<wgpu::Surface<'static>, RenderError>>;

pub(crate) struct SurfaceState {
    pub surface: wgpu::Surface<'static>,
    pub config: wgpu::SurfaceConfiguration,
    /// Format of the views drawn through when it differs from the surface format.
    pub view_format: Option<wgpu::TextureFormat>,
    /// Creates a fresh surface from the window after `Lost`.
    pub recreate: Recreate,
}

/// The surface and render-target formats for a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FormatChoice {
    pub surface: wgpu::TextureFormat,
    /// Format pipelines render to (the non-sRGB twin when blending in encoded space).
    pub render: wgpu::TextureFormat,
    pub view_formats: Vec<wgpu::TextureFormat>,
    /// The target is sRGB and cannot be viewed as its Unorm twin: the shader must decode.
    pub decode_srgb: bool,
}

/// Pick a surface format. Blending happens on sRGB-encoded values, so the 8-bit non-sRGB
/// format is preferred. Only 8-bit RGBA/BGRA formats are ever chosen (never `Rgba16Float` or
/// `Rgb10a2`), because colors are 8-bit sRGB and stored bytes are expected to be 8-bit.
pub(crate) fn choose_format(
    formats: &[wgpu::TextureFormat],
    view_formats_supported: bool,
) -> Option<FormatChoice> {
    use wgpu::TextureFormat as F;
    const OK: [F; 4] = [
        F::Bgra8Unorm,
        F::Rgba8Unorm,
        F::Bgra8UnormSrgb,
        F::Rgba8UnormSrgb,
    ];
    let first = formats.iter().copied().find(|f| OK.contains(f))?;
    let unorm = first.remove_srgb_suffix();
    Some(if formats.contains(&unorm) {
        FormatChoice {
            surface: unorm,
            render: unorm,
            view_formats: Vec::new(),
            decode_srgb: false,
        }
    } else if view_formats_supported {
        FormatChoice {
            surface: first,
            render: unorm,
            view_formats: vec![unorm],
            decode_srgb: false,
        }
    } else {
        FormatChoice {
            surface: first,
            render: first,
            view_formats: Vec::new(),
            decode_srgb: true,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::TextureFormat as F;

    // spec: rendering/on-demand-redraw
    #[test]
    fn acquire_outcomes_map_to_distinct_actions() {
        use wgpu::CurrentSurfaceTexture as T;
        assert_eq!(classify(&T::Timeout), Acquire::Timeout);
        assert_eq!(classify(&T::Occluded), Acquire::Occluded);
        assert_eq!(classify(&T::Outdated), Acquire::Reconfigure);
        assert_eq!(classify(&T::Validation), Acquire::Reconfigure);
        assert_eq!(classify(&T::Lost), Acquire::Recreate);
        // Occluded is not a skip: the app reports it as presented so a hidden window is shown.
        assert_ne!(classify(&T::Occluded), classify(&T::Timeout));
    }

    #[test]
    fn prefers_unorm_twin_when_offered() {
        let c = choose_format(&[F::Bgra8UnormSrgb, F::Bgra8Unorm], false).unwrap();
        assert_eq!((c.surface, c.render), (F::Bgra8Unorm, F::Bgra8Unorm));
        assert!(c.view_formats.is_empty() && !c.decode_srgb);
    }

    #[test]
    fn srgb_only_surface_uses_view_format_when_supported() {
        let c = choose_format(&[F::Bgra8UnormSrgb], true).unwrap();
        assert_eq!(c.surface, F::Bgra8UnormSrgb);
        assert_eq!(c.render, F::Bgra8Unorm);
        assert_eq!(c.view_formats, vec![F::Bgra8Unorm]);
        assert!(!c.decode_srgb);
    }

    #[test]
    fn srgb_only_surface_decodes_in_shader_as_last_resort() {
        let c = choose_format(&[F::Rgba8UnormSrgb], false).unwrap();
        assert_eq!(
            (c.surface, c.render),
            (F::Rgba8UnormSrgb, F::Rgba8UnormSrgb)
        );
        assert!(c.decode_srgb);
    }

    #[test]
    fn never_picks_wide_or_float_formats() {
        assert!(choose_format(&[F::Rgba16Float, F::Rgb10a2Unorm], true).is_none());
        let c = choose_format(&[F::Rgba16Float, F::Rgb10a2Unorm, F::Rgba8Unorm], true).unwrap();
        assert_eq!(c.surface, F::Rgba8Unorm);
    }
}
