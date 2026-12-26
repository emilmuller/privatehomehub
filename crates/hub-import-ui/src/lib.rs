//! The page where people bring their old life along. `hub-import` does the work with files, on this computer, and the hub
//! itself stays connected to other systems. A page in a browser only shows those.

#[cfg(not(target_family = "wasm"))]
mod bring;
mod connect;
#[cfg(not(target_family = "wasm"))]
mod found;
#[cfg(not(target_family = "wasm"))]
mod guide;
#[cfg(not(target_family = "wasm"))]
mod importer;
#[cfg(not(target_family = "wasm"))]
mod page;
mod steps;

#[cfg(not(target_family = "wasm"))]
pub use bring::BRING;
pub use connect::PhotoSources;
