use std::io::Write;
use std::time::Duration;

use anyhow::Context;
use flate2::write::GzEncoder;
use flate2::Compression;
use url::{Host, Url};

pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// One gzip JSONL batch on its way to an ingest endpoint.
pub struct GzipJsonlPost<'a> {
    pub url: &'a str,
    pub bearer_token: &'a str,
    pub user_agent: &'a str,
    pub extra_headers: &'a [(&'a str, &'a str)],
    pub lines: &'a [String],
}

/// Refuses an endpoint that would carry the body in clear text; plain http is left to
/// loopback addresses, where a local test worker listens.
pub fn ensure_encrypted_endpoint(endpoint_url: &str) -> anyhow::Result<()> {
    let parsed = Url::parse(endpoint_url).context("the endpoint is not a URL")?;

    let is_loopback = match parsed.host() {
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        Some(Host::Domain(domain)) => domain == "localhost",
        None => false,
    };
    match parsed.scheme() {
        "https" => Ok(()),
        "http" if is_loopback => Ok(()),
        scheme => anyhow::bail!("refusing to send to a {scheme} endpoint that is not loopback"),
    }
}

/// The response of a 2xx answer; any other status is an error, a redirect included.
pub fn post_gzip_jsonl(post: &GzipJsonlPost) -> anyhow::Result<ureq::Response> {
    ensure_encrypted_endpoint(post.url)?;

    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(post.lines.join("\n").as_bytes())?;
    let body = encoder.finish()?;

    let agent = ureq::AgentBuilder::new().redirects(0).build();
    let mut request = agent
        .post(post.url)
        .timeout(REQUEST_TIMEOUT)
        .set("Authorization", &format!("Bearer {}", post.bearer_token))
        .set("Content-Type", "application/x-ndjson")
        .set("Content-Encoding", "gzip")
        .set("User-Agent", post.user_agent);
    for (name, value) in post.extra_headers {
        request = request.set(name, value);
    }
    let response = request
        .send_bytes(&body)
        .context("gzip JSONL batch POST failed")?;

    let status = response.status();
    anyhow::ensure!(
        (200..300).contains(&status),
        "the endpoint answered HTTP {status} instead of accepting the batch"
    );
    Ok(response)
}

/// Why a send failed, without the address it was sent to.
pub fn describe_send_failure(error: &anyhow::Error) -> String {
    match error.downcast_ref::<ureq::Error>() {
        Some(ureq::Error::Status(status, _)) => format!("HTTP {status}"),
        Some(ureq::Error::Transport(transport)) => transport.kind().to_string(),
        None => error.root_cause().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn a_failed_connection_is_described_without_the_address() {
        let post = GzipJsonlPost {
            url: "http://127.0.0.1:1/v1/turns",
            bearer_token: "token",
            user_agent: "test",
            extra_headers: &[],
            lines: &[],
        };

        let error = post_gzip_jsonl(&post).expect_err("unreachable");

        assert!(!describe_send_failure(&error).contains("127.0.0.1"));
    }

    fn answer_one_post(status_line: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!(
            "http://{}/v1/turns",
            listener.local_addr().expect("address")
        );

        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut received = [0; 1024];
            let _ = stream.read(&mut received);
            let response = format!(
                "HTTP/1.1 {status_line}\r\nLocation: /elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(response.as_bytes());
        });
        url
    }

    #[test]
    fn a_redirect_is_not_an_accepted_batch() {
        for status_line in [
            "302 Found",
            "307 Temporary Redirect",
            "308 Permanent Redirect",
        ] {
            let url = answer_one_post(status_line);
            let post = GzipJsonlPost {
                url: &url,
                bearer_token: "token",
                user_agent: "test",
                extra_headers: &[],
                lines: &[],
            };

            let error = post_gzip_jsonl(&post).expect_err(status_line);

            assert!(error.to_string().contains("HTTP 30"), "{status_line}");
        }
    }

    #[test]
    fn https_endpoints_are_accepted() {
        assert!(ensure_encrypted_endpoint("https://example.invalid/v1/turns").is_ok());
    }

    #[test]
    fn plain_http_is_accepted_only_on_loopback() {
        for loopback in [
            "http://127.0.0.1:8787/v1/turns",
            "http://localhost:8787/v1/turns",
            "http://[::1]:8787/v1/turns",
        ] {
            assert!(ensure_encrypted_endpoint(loopback).is_ok(), "{loopback}");
        }
        for remote in [
            "http://example.invalid/v1/turns",
            "http://192.168.0.10/v1/turns",
            "http://localhost.example.invalid/v1/turns",
        ] {
            assert!(ensure_encrypted_endpoint(remote).is_err(), "{remote}");
        }
    }

    #[test]
    fn other_schemes_and_malformed_urls_are_refused() {
        assert!(ensure_encrypted_endpoint("ftp://127.0.0.1/turns").is_err());
        assert!(ensure_encrypted_endpoint("not a url").is_err());
    }

    #[test]
    fn a_post_to_a_remote_http_endpoint_fails_before_any_connection() {
        let post = GzipJsonlPost {
            url: "http://example.invalid/v1/turns",
            bearer_token: "token",
            user_agent: "test",
            extra_headers: &[],
            lines: &[],
        };

        let error = post_gzip_jsonl(&post).expect_err("refused");

        assert!(error.to_string().contains("not loopback"));
    }
}
