//! Where a library comes from: a library file on this computer, or a link to a team library on a
//! server. Team libraries need a server, which this build doesn't talk to: a link is recognised
//! (so it can be shown and refused) but never fetched. The engine never opens a socket.

use std::sync::Arc;

use figcraft_doc::PublishedLibrary;

use crate::{EngineError, Result, Session};

/// What a server library link says when its server can't be reached.
pub const NOT_FETCHED: &str = "team libraries on a server aren't available in this build";

/// Whether a library's path is a share link of a file on a server (else it is a library file).
pub fn is_server_link(path: &str) -> bool {
    let p = path.trim_start().to_ascii_lowercase();
    ["design-s://", "ws://", "wss://"].iter().any(|s| p.starts_with(s))
}

/// A library path to show: a server link without its token.
pub fn shown_path(path: &str) -> String {
    if !is_server_link(path) {
        return path.to_string();
    }
    let Some(at) = path.find("token=") else { return path.to_string() };
    let end = path.get(at..).and_then(|rest| rest.find('&')).map_or(path.len(), |e| at + e);
    format!("{}token=…{}", path.get(..at).unwrap_or_default(), path.get(end..).unwrap_or_default())
}

impl Session {
    /// The published library at `path`: a library file (read again when it changed). A server
    /// library link is refused.
    pub fn load_library(&mut self, path: &str) -> Result<Arc<PublishedLibrary>> {
        self.fetch_library(path, false)
    }

    /// [`load_library`](Self::load_library); `fresh` is kept for callers (`library.updates`,
    /// `library.list`) and has no effect without a live server.
    pub fn fetch_library(&mut self, path: &str, _fresh: bool) -> Result<Arc<PublishedLibrary>> {
        if is_server_link(path) {
            return match self.libraries.cached(path) {
                Some(Ok(lib)) => Ok(lib.clone()),
                Some(Err(e)) => Err(EngineError::Other(e.to_string())),
                None => Err(EngineError::Other(NOT_FETCHED.into())),
            };
        }
        // A library link is stored in the document, so opening someone else's file would
        // otherwise reach whatever path it names. Only a path on this computer is followed: a
        // network share would make opening a document contact that server, and on Windows
        // send the credentials of whoever opened it.
        if !craft_docpath::is_local(path) {
            return Err(EngineError::Other(format!("{path}: a library is opened only from this computer")));
        }
        self.libraries.load(path)
    }
}
