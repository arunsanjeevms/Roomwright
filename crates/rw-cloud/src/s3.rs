//! Storage that understands Amazon's S3, which many providers and also Google do.
//!
//! Every request is signed with the secret key, which itself is never sent. The
//! signature covers a checksum of the data, so the server notices if anything has changed
//! on the way.

use std::{fs::File, io::Read, path::Path, sync::Mutex};

use data_encoding::HEXLOWER;
use jiff::{Timestamp, tz::TimeZone};
use rw_win::web::{Answer, Body, Request, Web};
use url::Url;

use crate::{
    Secret, SendError,
    storage::{Storage, Watch, patiently, refused},
    words::{element, escape, escape_path, keyed, sha256},
};

/// Files up to this size are sent in one go, and larger ones in parts like this.
const PART: u64 = 8 << 20;
/// Amazon takes at most 10,000 parts.
const MOST_PARTS: u64 = 9_000;

/// Signs requests with version 4 of Amazon's signatures.
#[derive(Clone, Debug)]
pub(crate) struct Signer {
    pub(crate) key: String,
    pub(crate) secret: Secret,
    pub(crate) region: String,
}

impl Signer {
    /// What goes into the header "Authorization". `headers` have small letters and are in
    /// alphabetical order, and `query` has its parts in order as well.
    pub(crate) fn sign(
        &self,
        (method, path, query): (&str, &str, &str),
        headers: &[(&str, &str)],
        (body, moment): (&str, &str),
    ) -> String {
        let names: Vec<_> = headers.iter().map(|(name, _)| *name).collect();
        let names = names.join(";");
        let lines: String =
            headers.iter().map(|(name, value)| format!("{name}:{}\n", value.trim())).collect();
        let request = format!("{method}\n{path}\n{query}\n{lines}\n{names}\n{body}");
        let day = moment.get(..8).unwrap_or(moment);
        let scope = format!("{day}/{}/s3/aws4_request", self.region);
        let request = HEXLOWER.encode(&sha256(request.as_bytes()));
        let text = format!("AWS4-HMAC-SHA256\n{moment}\n{scope}\n{request}");

        let first = zeroize::Zeroizing::new(format!("AWS4{}", self.secret.text()));
        let by_day = keyed(first.as_bytes(), day.as_bytes());
        let by_region = keyed(&by_day, self.region.as_bytes());
        let key = keyed(&keyed(&by_region, b"s3"), b"aws4_request");
        let signature = HEXLOWER.encode(&keyed(&key, text.as_bytes()));
        let who = &self.key;
        format!(
            "AWS4-HMAC-SHA256 Credential={who}/{scope}, SignedHeaders={names}, Signature={signature}"
        )
    }
}

pub(crate) struct S3 {
    web: Web,
    /// Without a path.
    server: Url,
    bucket: String,
    signer: Signer,
    /// One part of a file. It is large, so it is used again.
    part: Mutex<Vec<u8>>,
}

impl S3 {
    pub(crate) fn new(web: Web, server: Url, bucket: String, signer: Signer) -> Self {
        Self { web, server, bucket, signer, part: Mutex::default() }
    }

    fn ask(
        &self,
        method: &str,
        (to, query): (&[String], &[(&str, &str)]),
        body: &[u8],
        watch: Watch<'_>,
    ) -> Result<Answer, SendError> {
        let parts = [self.bucket.as_str()].into_iter().chain(to.iter().map(String::as_str));
        let path = format!("/{}", escape_path(parts));
        let mut query: Vec<_> = query
            .iter()
            .map(|(name, value)| format!("{}={}", escape(name), escape(value)))
            .collect();
        query.sort_unstable();
        let query = query.join("&");
        let mut address = self.server.clone();
        address.set_path(&path);
        address.set_query((!query.is_empty()).then_some(&query));

        let host = match (address.host_str(), address.port()) {
            (Some(host), Some(port)) => format!("{host}:{port}"),
            (host, _) => host.unwrap_or_default().to_owned(),
        };
        let now = Timestamp::now().to_zoned_datetime(TimeZone::UTC);
        let moment = now.strftime("%Y%m%dT%H%M%SZ").to_string();
        let sum = HEXLOWER.encode(&sha256(body));
        let signed =
            [("host", host.as_str()), ("x-amz-content-sha256", &sum), ("x-amz-date", &moment)];
        let signature = self.signer.sign((method, &path, &query), &signed, (&sum, &moment));
        let headers = [
            ("Authorization", signature),
            ("x-amz-content-sha256", sum.clone()),
            ("x-amz-date", moment.clone()),
        ];
        let request =
            Request { method, address: &address, headers: &headers, body: Body::Bytes(body) };
        let answer = self.web.ask(request, &mut |sent| watch(sent))?;
        // Joining the parts can still fail after it has begun to answer.
        let has_failed = element(&answer.text(), "Error").is_some();
        if answer.is_good() && !has_failed { Ok(answer) } else { Err(refused(&answer)) }
    }

    fn send_in_parts(
        &self,
        file: &mut File,
        length: u64,
        to: &[String],
        watch: Watch<'_>,
    ) -> Result<(), SendError> {
        let begun =
            patiently(watch, || self.ask("POST", (to, &[("uploads", "")]), &[], &|_| true))?;
        let id = element(&begun.text(), "UploadId").ok_or(SendError::NotUnderstood)?;
        let result = self.send_parts(file, length, (to, &id), watch);
        if result.is_err() {
            // The parts would lie there unseen, and cost money.
            let _ = self.ask("DELETE", (to, &[("uploadId", &id)]), &[], &|_| true);
        }
        result
    }

    fn send_parts(
        &self,
        file: &mut File,
        length: u64,
        (to, id): (&[String], &str),
        watch: Watch<'_>,
    ) -> Result<(), SendError> {
        let size = PART.max(length.div_ceil(MOST_PARTS));
        let mut part = self.part.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (mut list, mut sent) = (String::new(), 0);
        for number in 1.. {
            part.clear();
            let taken = file.by_ref().take(size.min(length - sent)).read_to_end(&mut part);
            let taken = taken.map_err(SendError::File)? as u64;
            if taken == 0 {
                break;
            }
            let number = number.to_string();
            let query = [("partNumber", number.as_str()), ("uploadId", id)];
            let so_far = |more| watch(sent + more);
            let answer = patiently(watch, || self.ask("PUT", (to, &query), &part, &so_far))?;
            let tag = answer.header("ETag").ok_or(SendError::NotUnderstood)?;
            let tag = tag.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
            list += &format!("<Part><PartNumber>{number}</PartNumber><ETag>{tag}</ETag></Part>");
            sent += taken;
        }
        if sent != length {
            return Err(SendError::Changed);
        }
        let list = format!("<CompleteMultipartUpload>{list}</CompleteMultipartUpload>");
        let join = || self.ask("POST", (to, &[("uploadId", id)]), list.as_bytes(), &|_| true);
        patiently(watch, join).map(drop)
    }
}

impl Storage for S3 {
    fn send(&self, file: &Path, to: &[String], watch: Watch<'_>) -> Result<(), SendError> {
        let mut file = File::open(file).map_err(SendError::File)?;
        let length = file.metadata().map_err(SendError::File)?.len();
        if length > PART {
            return self.send_in_parts(&mut file, length, to, watch);
        }
        let mut part = self.part.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        part.clear();
        file.read_to_end(&mut part).map_err(SendError::File)?;
        patiently(watch, || self.ask("PUT", (to, &[]), &part, watch)).map(drop)
    }

    fn delete(&self, to: &[String]) -> Result<(), SendError> {
        self.ask("DELETE", (to, &[]), &[], &|_| true).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    /// Amazon's own examples: docs.aws.amazon.com/AmazonS3/latest/API/sig-v4-header-based-auth.html
    #[test]
    fn signatures_are_the_ones_from_amazons_examples() {
        let signer = Signer {
            key: "AKIAIOSFODNN7EXAMPLE".into(),
            secret: Secret::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
            region: "us-east-1".into(),
        };
        let (host, moment) = ("examplebucket.s3.amazonaws.com", "20130524T000000Z");
        let get = |range: &[(&'static str, &'static str)], query| {
            let mut headers = vec![("host", host)];
            headers.extend_from_slice(range);
            headers.extend([("x-amz-content-sha256", EMPTY), ("x-amz-date", moment)]);
            let path = if range.is_empty() { "/" } else { "/test.txt" };
            signer.sign(("GET", path, query), &headers, (EMPTY, moment))
        };
        let signed = get(&[("range", "bytes=0-9")], "");
        assert_eq!(
            signed,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, \
             SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, \
             Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
        let lifecycle = "fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543";
        assert!(get(&[], "lifecycle=").ends_with(lifecycle), "{}", get(&[], "lifecycle="));
        let list = "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7";
        assert!(get(&[], "max-keys=2&prefix=J").ends_with(list));

        let sum = HEXLOWER.encode(&sha256(b"Welcome to Amazon S3."));
        let headers = [
            ("date", "Fri, 24 May 2013 00:00:00 GMT"),
            ("host", host),
            ("x-amz-content-sha256", &sum),
            ("x-amz-date", moment),
            ("x-amz-storage-class", "REDUCED_REDUNDANCY"),
        ];
        let signed = signer.sign(("PUT", "/test%24file.text", ""), &headers, (&sum, moment));
        let put = "98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd";
        assert!(signed.ends_with(put), "{signed}");
    }
}
