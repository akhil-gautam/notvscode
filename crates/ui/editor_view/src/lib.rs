//! The editor on screen: `EditorView` (a gpui entity owning an `nv_editor::Editor`) and
//! `EditorElement`, whose prepaint builds a gpui-free [`plan::RenderPlan`] and whose paint
//! draws it.
pub mod cache;
mod content_widget;
mod dnd;
mod element;
pub mod find_widget;
mod fold;
pub mod frame_clock;
mod highlights;
mod inline;
mod input;
mod link;
mod message;
pub mod minimap;
pub mod overview;
pub mod plan;
pub mod scrollbars;
pub mod sticky;
mod sticky_view;
pub mod whitespace;
pub mod zoom;
pub use sticky_view::STICKY_COMMANDS;
mod lens;
pub mod style;
mod view;
mod zones;

pub use content_widget::{ContentWidget, LineBox, Placement, WidgetPlacement};
pub use element::EditorElement;
#[doc(hidden)]
pub use element::Shaped;
pub use inline::{
    DecorationOwner, InjectSide, InjectStyle, InlayKind, InlineClick, InlineDecoration, OnClick,
};
pub use lens::{LensCell, LensLine, LensPiece, LensStyle, OnLensClick};
pub use plan::WordHighlight;
pub use style::{
    BracketStyle, CONTROL_BACKGROUND, CONTROL_FOREGROUND, DiffStyle, EditorStyle, FindStyle,
    GuideStyle, HighlightStyle, InlayStyle, MINIMAP_HIDE_DELAY, MINIMAP_SHADOW_ALPHA,
    MINIMAP_SHADOW_WIDTH, MessageStyle, MinimapStyle, Paint, SemanticPaint, SimpleWidget,
    StickyStyle, TokenPaint,
};
pub use view::{CONTEXT_KEYS, DecorationState, EditorEvent, EditorView, SYNTAX_POLL_INTERVAL};
