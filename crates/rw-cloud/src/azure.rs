//! Microsoft's Azure Blob Storage, with an address for a container that has the
//! permission in it.

use std::{
    fs::File,
    io::Read,
    path::Path,
    sync::{Mutex, PoisonError},
};

use data_encoding::BASE64;
use rw_win::web::{Answer, Body, Request, Web};
use url::Url;

use crate::{
    Secret, SendError,
    storage::{Storage, Watch, patiently, refused},
    words::{escape, escape_path},
};

/// Larger files are sent in blocks of this size.
const BLOCK: u64 = 8 << 20;
/// Azure takes at most 50,000 blocks.
const MOST_BLOCKS: u64 = 45_000;

pub(crate) struct Azure {
    web: Web,
    /// Where the container is, without a slash at the end.
    container: Url,
    /// What Azure calls a shared access signature: "sv=…&sig=…".
    permission: Secret,
    block: Mutex<Vec<u8>>,
}

impl Azure {
    pub(crate) fn new(web: Web, container: Url, permission: Secret) -> Self {
        Self { web, container, permission, block: Mutex::default() }
    }

    fn ask(
        &self,
        method: &str,
        (to, query): (&[String], &str),
        body: &[u8],
        watch: Watch<'_>,
    ) -> Result<Answer, SendError> {
        let mut address = self.container.clone();
        let container = address.path().trim_end_matches('/');
        let path = format!("{container}/{}", escape_path(to.iter().map(String::as_str)));
        address.set_path(&path);
        address.set_query(Some(&format!("{query}{}", self.permission.text())));
        let mut headers = Vec::new();
        if method == "PUT" && query.is_empty() {
            headers.push(("x-ms-blob-type", "BlockBlob".to_owned()));
        }
        let request =
            Request { method, address: &address, headers: &headers, body: Body::Bytes(body) };
        let answer = self.web.ask(request, &mut |sent| watch(sent))?;
        if answer.is_good() { Ok(answer) } else { Err(refused(&answer)) }
    }
}

impl Storage for Azure {
    fn send(&self, file: &Path, to: &[String], watch: Watch<'_>) -> Result<(), SendError> {
        let mut file = File::open(file).map_err(SendError::File)?;
        let length = file.metadata().map_err(SendError::File)?.len();
        let mut block = self.block.lock().unwrap_or_else(PoisonError::into_inner);
        if length <= BLOCK {
            block.clear();
            file.read_to_end(&mut block).map_err(SendError::File)?;
            return patiently(watch, || self.ask("PUT", (to, ""), &block, watch)).map(drop);
        }
        let size = BLOCK.max(length.div_ceil(MOST_BLOCKS));
        let (mut list, mut sent) = (String::new(), 0);
        for number in 1.. {
            block.clear();
            let taken = file.by_ref().take(size.min(length - sent)).read_to_end(&mut block);
            let taken = taken.map_err(SendError::File)? as u64;
            if taken == 0 {
                break;
            }
            // All names need the same length.
            let name = BASE64.encode(format!("{number:08}").as_bytes());
            let query = format!("comp=block&blockid={}&", escape(&name));
            let so_far = |more| watch(sent + more);
            patiently(watch, || self.ask("PUT", (to, &query), &block, &so_far))?;
            list += &format!("<Latest>{name}</Latest>");
            sent += taken;
        }
        if sent != length {
            return Err(SendError::Changed);
        }
        // Blocks that aren't joined are thrown away by Azure after a week.
        let list = format!("<?xml version=\"1.0\"?><BlockList>{list}</BlockList>");
        let join = || self.ask("PUT", (to, "comp=blocklist&"), list.as_bytes(), &|_| true);
        patiently(watch, join).map(drop)
    }

    fn delete(&self, to: &[String]) -> Result<(), SendError> {
        self.ask("DELETE", (to, ""), &[], &|_| true).map(drop)
    }
}
