# Spec Delta

## ADDED Requirements

### Requirement: Content change records
A `Document` SHALL be able to record, once enabled, one content-change batch for each applied edit batch. Each batch holds the validated pre-edit ranges with their EOL-normalized inserted text, in the coordinates of that batch, and the buffer as it is right after the batch, mirroring VS Code's `IModelContentChangedEvent.changes`. Every content mutation SHALL be recorded: typing, deleting, cut, paste, undo and redo. Batches that change nothing SHALL be dropped. Changing only the end-of-line sequence changes no line content and SHALL record no batch. Recording SHALL be off by default, so documents that don't use it pay nothing.

#### Scenario: Typing and undo are recorded
- **WHEN** recording is enabled, `x` is typed at `(0,1)` of `"ab"`, and the edit is undone
- **THEN** two batches are taken: the first holds the range `(0,1)–(0,1)` with text `x` and a buffer of `"axb"`; the second holds the range `(0,1)–(0,2)` with empty text and a buffer of `"ab"`

#### Scenario: Multi-cursor batch
- **WHEN** recording is enabled and `z` is typed with cursors at `(0,0)` and `(1,0)`
- **THEN** one batch holds both ranges, in pre-edit coordinates

#### Scenario: Off by default
- **WHEN** recording was never enabled and text is typed
- **THEN** taking the content changes returns no batches
