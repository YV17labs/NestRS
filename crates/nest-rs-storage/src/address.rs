//! [`Address`] — where a client of the store dials, read as object_store's
//! HTTP client reads it, so one it cannot dial refuses the boot.

/// An address a client of the store dials, parsed the two ways the client
/// parses a request's address: the `http::Uri` its request builder makes of
/// the string, then that URI said back and parsed as its reqwest service
/// parses it. object_store 0.14 `expect`s the first (`client/retry.rs`,
/// `aws/credential.rs`) and unwraps the second (`client/http/connection.rs`),
/// so an address is refused here or panics its first request
/// (`.claude/upstream/object_store.md`). Its scheme is `http` or `https`.
#[derive(Clone)]
pub(crate) struct Address {
    written: String,
    dialed: url::Url,
}

impl std::fmt::Debug for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Address")
            .field(&nest_rs_config::endpoint_shown(&self.written))
            .finish()
    }
}

impl Address {
    /// `written` as the client dials it, or why it cannot: the parser's own
    /// kind, which quotes nothing of the value.
    pub(crate) fn parse(written: &str) -> std::result::Result<Self, String> {
        let why =
            |kind: &dyn std::fmt::Display| format!("is not a URL the HTTP client dials: {kind}");
        let uri = written
            .parse::<http::Uri>()
            .map_err(|refused| why(&refused))?;
        let dialed = uri
            .to_string()
            .parse::<url::Url>()
            .map_err(|refused| why(&refused))?;
        if !matches!(dialed.scheme(), "http" | "https") {
            return Err(why(&"its scheme is neither http nor https"));
        }
        Ok(Self {
            written: written.to_owned(),
            dialed,
        })
    }

    /// `scheme://{host}{rest}`, refused when a part written into the host or
    /// after it — a region, a bucket, a relative URI — names another host.
    pub(crate) fn on_host(
        scheme: &str,
        host: &str,
        rest: &str,
    ) -> std::result::Result<Self, String> {
        let address = Self::parse(&format!("{scheme}://{host}{rest}"))?;
        if address.dialed.host_str() != Some(host.to_ascii_lowercase().as_str()) {
            return Err("names another host than the one it is written in".to_owned());
        }
        Ok(address)
    }

    /// The address as written, as object_store is handed it.
    pub(crate) fn as_str(&self) -> &str {
        &self.written
    }

    /// The address as the client dials it.
    pub(crate) fn dialed(&self) -> &url::Url {
        &self.dialed
    }
}

/// AWS's own host for `service` in `region`.
pub(crate) fn aws_host(service: &str, region: &str) -> String {
    format!("{service}.{region}.amazonaws.com")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIALS: &str = "is not a URL the HTTP client dials: ";

    #[test]
    fn an_address_is_read_as_the_http_client_reads_it() {
        for dialed in [
            "https://minio:9000",
            "https://minio:9000/",
            "http://127.0.0.1:9000",
            "https://[::1]:9000",
            "https://user:s3cr3t@minio:9000",
        ] {
            Address::parse(dialed).unwrap_or_else(|why| panic!("{dialed}: {why}"));
        }
        for refused in [
            "https://minio:9000x/s3cr3t",
            "https://minio:99999/s3cr3t",
            "https://minio:9000/s3cr3t ",
            " https://minio/s3cr3t",
            "minio:9000",
            "minio:9000/s3cr3t",
            "ftp://minio/s3cr3t",
            "/s3cr3t",
            "",
        ] {
            let why = Address::parse(refused).expect_err(refused);
            assert!(why.starts_with(DIALS), "{refused:?}: {why}");
            assert!(!why.contains("s3cr3t"), "{why}");
        }
        let shown = format!("{:?}", Address::parse("https://user:s3cr3t@minio:9000"));
        assert!(!shown.contains("s3cr3t"), "{shown}");
    }

    #[test]
    fn a_part_written_into_a_host_names_no_other() {
        for region in ["us-east-1", "eu-west-3", "garage"] {
            Address::on_host("https", &aws_host("s3", region), "")
                .unwrap_or_else(|why| panic!("{region}: {why}"));
        }
        for region in [
            "eu-west-1:",
            "us-east-1:x",
            "other.example/s3cr3t",
            "x@other.example",
            "us east",
            "%41",
        ] {
            let why = Address::on_host("https", &aws_host("s3", region), "").expect_err(region);
            assert!(!why.contains("s3cr3t"), "{why}");
        }
        Address::on_host("http", "169.254.170.2", "@other.example/x")
            .expect_err("a relative URI naming another host");
    }
}
