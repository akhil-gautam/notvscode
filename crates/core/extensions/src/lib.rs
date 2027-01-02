//! Extensions on disk and in the store: what a package says of itself, unpacking one safely, the
//! list of installed ones, and Open VSX. No UI, and nothing here runs an extension's code.
//!
//! Packages come from strangers. Until the user says otherwise a package is only data: names are
//! checked before they become paths or addresses, and sizes before they are written.
pub mod gallery;
pub mod id;
pub mod manifest;
pub mod memory;
pub mod runtime;
pub mod session;
pub mod store;
pub mod vsix;

pub use gallery::{Curl, Fetch, FetchError, Found, Gallery, GalleryError, Release};
pub use id::ExtensionId;
pub use manifest::{Manifest, ManifestError, Untrusted, runs_on};
pub use memory::Memory;
pub use runtime::{Build, Runtime, RuntimeError};
pub use semver::Version;
pub use store::{Installed, Store, StoreError};
pub use vsix::{Limits, UnpackError};

/// The VS Code version extensions run on here.
pub const VSCODE: &str = nv_exthost::VERSION;
