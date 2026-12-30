//! WebDAV, which Nextcloud, ownCloud and many network drives understand.

use std::{
    collections::HashSet,
    fs::File,
    path::Path,
    sync::{Mutex, PoisonError},
};

use data_encoding::BASE64;
use rw_win::web::{Answer, Body, Request, Web, WebError};
use url::Url;

use crate::{
    Secret, SendError,
    storage::{Storage, Watch, refused},
    words::escape_path,
};

pub(crate) struct WebDav {
    web: Web,
    root: Url,
    user: String,
    password: Secret,
    /// Folders that are there for certain.
    folders: Mutex<HashSet<Vec<String>>>,
}

impl WebDav {
    pub(crate) fn new(web: Web, root: Url, user: String, password: Secret) -> Self {
        Self { web, root, user, password, folders: Mutex::default() }
    }

    fn ask(
        &self,
        method: &str,
        to: &[String],
        body: Body<'_>,
        watch: Watch<'_>,
    ) -> Result<Answer, SendError> {
        let mut address = self.root.clone();
        let root = address.path().trim_end_matches('/');
        let end = if method == "MKCOL" { "/" } else { "" };
        let path = format!("{root}/{}{end}", escape_path(to.iter().map(String::as_str)));
        address.set_path(&path);
        // The connection is encrypted, so nobody else can read this.
        let who = format!("{}:{}", self.user, self.password.text());
        let headers = [("Authorization", format!("Basic {}", BASE64.encode(who.as_bytes())))];
        let request = Request { method, address: &address, headers: &headers, body };
        Ok(self.web.ask(request, &mut |sent| watch(sent))?)
    }

    fn make_folder(&self, folder: &[String]) -> Result<(), SendError> {
        let is_known = |folder: &[String]| {
            self.folders.lock().unwrap_or_else(PoisonError::into_inner).contains(folder)
        };
        for depth in 1..=folder.len() {
            let folder = &folder[..depth];
            if is_known(folder) {
                continue;
            }
            let answer = self.ask("MKCOL", folder, Body::Nothing, &|_| true)?;
            // It says "not allowed" if there is one already.
            if !answer.is_good() && answer.status != 405 {
                return Err(refused(&answer));
            }
            self.folders.lock().unwrap_or_else(PoisonError::into_inner).insert(folder.to_vec());
        }
        Ok(())
    }
}

impl Storage for WebDav {
    fn send(&self, from: &Path, to: &[String], watch: Watch<'_>) -> Result<(), SendError> {
        if let Some((_, folder)) = to.split_last() {
            self.make_folder(folder)?;
        }
        let mut file = File::open(from).map_err(SendError::File)?;
        let length = file.metadata().map_err(SendError::File)?.len();
        let answer = match self.ask("PUT", to, Body::From(&mut file, length), watch) {
            Err(SendError::Web(WebError::File(error)))
                if error.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                return Err(SendError::Changed);
            }
            answer => answer?,
        };
        if answer.is_good() {
            return Ok(());
        }
        // Somebody may have deleted the folder meanwhile.
        self.folders.lock().unwrap_or_else(PoisonError::into_inner).clear();
        Err(refused(&answer))
    }

    fn delete(&self, to: &[String]) -> Result<(), SendError> {
        let answer = self.ask("DELETE", to, Body::Nothing, &|_| true)?;
        if answer.is_good() { Ok(()) } else { Err(refused(&answer)) }
    }
}
