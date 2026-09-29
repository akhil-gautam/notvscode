//! The editor on screen: `EditorView` (a gpui entity owning an `nv_editor::Editor`) and
//! `EditorElement`, whose prepaint builds a gpui-free [`plan::RenderPlan`] and whose paint
//! draws it.
pub mod cache;
pub mod plan;
