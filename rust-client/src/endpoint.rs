//! One canonical HTTPS origin for WinHTTP, pairing and local device state.
use crate::Error;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Endpoint {
    host: String,
    port: u16,
}

impl Endpoint {
    // A deployment link fixes the entire origin. Never combine its grant with
    // the port field, a previously saved server or a redirected destination.
    pub fn from_link(value: &str) -> Option<(Self, Zeroizing<String>)> {
        let (origin, secret) = value
            .trim_end_matches(['\r', '\n'])
            .split_once("/#cb-connect=")?;
        let endpoint = Self::parse(origin)?;
        if origin != endpoint.origin()
            || secret.len() != 43
            || !secret
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return None;
        }
        Some((endpoint, Zeroizing::new(secret.to_owned())))
    }

    pub fn from_setup(address: &str, port: &str) -> Option<Self> {
        let authority = address.strip_prefix("https://").unwrap_or(address);
        let mut endpoint = Self::parse(&format!("https://{authority}"))?;
        if !port.is_empty() {
            let number = port.parse::<u16>().ok()?;
            if number == 0
                || number.to_string() != port
                || (authority.contains(':') && endpoint.port != number)
            {
                return None;
            }
            endpoint.port = number;
        }
        Some(endpoint)
    }

    // Same grammar as pairing.mjs serviceOrigin(). Parse before URL normalization so
    // paths, credentials, ambiguous ports and whitespace never reach WinHTTP.
    pub fn parse(value: &str) -> Option<Self> {
        let authority = value.strip_prefix("https://")?;
        let authority = authority.strip_suffix('/').unwrap_or(authority);
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => {
                if port.starts_with('0') || !port.bytes().all(|c| c.is_ascii_digit()) {
                    return None;
                }
                (host, port.parse::<u16>().ok()?)
            }
            None => (authority, 443),
        };
        if host.len() > 253 || !host.contains('.') {
            return None;
        }
        let tld = host.rsplit('.').next()?;
        if tld.len() < 2 || !tld.bytes().all(|c| c.is_ascii_alphabetic()) {
            return None;
        }
        for label in host.split('.') {
            if !(1..=63).contains(&label.len())
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            {
                return None;
            }
        }
        Some(Self {
            host: host.to_ascii_lowercase(),
            port,
        })
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn origin(&self) -> String {
        if self.port == 443 {
            format!("https://{}", self.host)
        } else {
            format!("https://{}:{}", self.host, self.port)
        }
    }

    pub fn pair_url(&self, ticket: &str) -> String {
        format!("{}/pilot/pair#{ticket}", self.origin())
    }

    fn digest(&self) -> String {
        format!("{:x}", Sha256::digest(self.origin().as_bytes()))
    }

    pub fn profile(&self, home: &Path) -> PathBuf {
        home.join("servers").join(self.digest())
    }

    pub fn pause_flag(&self) -> String {
        format!("PausedAllText-{}", self.digest())
    }

    pub fn load(home: &Path) -> io::Result<Option<Self>> {
        let file = match File::open(home.join("server.txt")) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let mut bytes = Vec::new();
        file.take(269).read_to_end(&mut bytes)?;
        Ok(std::str::from_utf8(&bytes).ok().and_then(Self::parse))
    }

    // The process-wide session.lock serializes writers.
    pub fn save(&self, home: &Path) -> io::Result<()> {
        let temp = home.join("server.tmp");
        let mut file = File::create(&temp)?;
        file.write_all(self.origin().as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(temp, home.join("server.txt"))
    }

    pub fn verify_health(&self, body: &[u8]) -> Result<(), Error> {
        #[derive(Deserialize)]
        struct Health {
            service: String,
            version: String,
            origin: String,
        }
        let reply: Health = serde_json::from_slice(body).map_err(|_| Error::Invalid)?;
        if reply.service != "clipbridge" || reply.version != "1.0" {
            return Err(Error::Upgrade);
        }
        if reply.origin != self.origin() {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_link_pins_the_origin_and_never_enters_settings_or_sync() {
        let origin = "https://a.test:8443";
        let link = format!("{origin}/#cb-connect={}", "x".repeat(43));
        assert_eq!(Endpoint::from_link(&link).unwrap().0.origin(), origin);
        assert!(Endpoint::from_link(&format!("{link}\r\n")).is_some());
        assert!(Endpoint::parse(&link).is_none());
        assert!(Endpoint::from_setup(&link, "443").is_none());
        assert!(!crate::safe_local_text(
            &format!("message {link}"),
            "unused"
        ));
        for bad in [
            link.replace("https:", "http:"),
            link.replace("a.test", "user@a.test"),
            link.replace("/#", "/x/#"),
            link.replace("/#", "//#"),
            format!("{link}x"),
            format!("{link}?x"),
            link[..link.len() - 1].into(),
            link.replace('x', "/"),
        ] {
            assert!(Endpoint::from_link(&bad).is_none());
        }
    }

    #[test]
    fn setup_accepts_separate_fields_and_pasted_https_origins() {
        for (address, port, expected) in [
            ("cb.123456.example", "", "https://cb.123456.example"),
            ("A.io", "8443", "https://a.io:8443"),
            ("https://a.io/", "443", "https://a.io"),
            ("https://a.io:8443/", "", "https://a.io:8443"),
            ("a.io:8443", "8443", "https://a.io:8443"),
        ] {
            assert_eq!(
                Endpoint::from_setup(address, port).unwrap().origin(),
                expected
            );
        }
        assert!(Endpoint::parse("cb.123456.example").is_none());
        for address in [
            "",
            "http://a.io",
            "a.io/path",
            "a.io?x",
            "a.io ",
            "a.io:443",
        ] {
            assert!(Endpoint::from_setup(address, "8443").is_none());
        }
        for port in ["0", "0443", "+443", "65536", "443/", "abc"] {
            assert!(Endpoint::from_setup("a.io", port).is_none());
        }
    }

    #[test]
    fn canonical_origin_controls_routing_pairing_and_consent() {
        let a = Endpoint::parse("https://A-1.Example.ORG:443/").unwrap();
        let b = Endpoint::parse("https://a-1.example.org").unwrap();
        let c = Endpoint::parse("https://a-1.example.org:65535/").unwrap();
        assert_eq!(a, b);
        assert_eq!((a.host(), a.port()), ("a-1.example.org", 443));
        assert_eq!(a.origin(), "https://a-1.example.org");
        assert_eq!(
            c.pair_url("test"),
            "https://a-1.example.org:65535/pilot/pair#test"
        );
        assert_eq!(Endpoint::parse("https://a.io:1").unwrap().port(), 1);
        let home = Path::new("test");
        assert_eq!(a.profile(home), b.profile(home));
        assert_eq!(a.pause_flag(), b.pause_flag());
        for other in [c, Endpoint::parse("https://b.example.org").unwrap()] {
            assert_ne!(a.profile(home), other.profile(home));
            assert_ne!(a.pause_flag(), other.pause_flag());
        }
        assert_ne!(a.profile(home), home);
        assert_ne!(a.pause_flag(), "Paused");
    }

    #[test]
    fn reject_ambiguous_or_non_dns_origins() {
        for value in [
            "http://a.io",
            "HTTPS://a.io",
            " https://a.io",
            "https://a.io\n",
            "https://localhost",
            "https://127.0.0.1",
            "https://[::1]",
            "https://a.1a",
            "https://a.x",
            "https://a..io",
            "https://a.io.",
            "https://.a.io",
            "https://-a.io",
            "https://a-.io",
            "https://a_b.io",
            "https://例.io",
            "https://x@a.io",
            "https://a.io/path",
            "https://a.io//",
            "https://a.io?",
            "https://a.io#x",
            "https://a.io:",
            "https://a.io:0",
            "https://a.io:0443",
            "https://a.io:65536",
            "https://a.io:+1",
            "https://a.io:1:2",
        ] {
            assert!(Endpoint::parse(value).is_none(), "{value}");
        }
        let label = "x".repeat(63);
        let host = format!("{label}.{label}.{label}.{}", "t".repeat(61));
        assert!(Endpoint::parse(&format!("https://{host}:65535/")).is_some());
        assert!(Endpoint::parse(&format!("https://{host}t")).is_none());
        assert!(Endpoint::parse(&format!("https://{label}x.io")).is_none());
    }

    #[test]
    fn health_requires_matching_origin_and_protocol() {
        let endpoint = Endpoint::parse("https://A.IO:443/").unwrap();
        let valid = r#"{"service":"clipbridge","version":"1.0","origin":"https://a.io"}"#;
        assert_eq!(endpoint.verify_health(valid.as_bytes()), Ok(()));
        for bad in [
            valid.replace("a.io", "a.io:9443"),
            valid.replace("a.io", "b.io"),
            valid.replace("clipbridge", "other"),
            valid.replace("1.0", "1.2"),
            "{}".into(),
            "<html>".into(),
        ] {
            assert!(endpoint.verify_health(bad.as_bytes()).is_err());
        }
    }

    #[test]
    fn settings_round_trip_only_the_address() {
        let home = std::env::temp_dir().join(format!("clipbridge-test-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        assert_eq!(Endpoint::load(&home).unwrap(), None);
        for value in ["https://One.io:443/", "https://two.io:8443"] {
            let ep = Endpoint::parse(value).unwrap();
            ep.save(&home).unwrap();
            assert_eq!(
                fs::read_to_string(home.join("server.txt")).unwrap(),
                ep.origin()
            );
            assert_eq!(Endpoint::load(&home).unwrap(), Some(ep));
        }
        assert_eq!(fs::read_dir(&home).unwrap().count(), 1);
        fs::write(home.join("server.txt"), b"https://one.io/invalid").unwrap();
        assert_eq!(Endpoint::load(&home).unwrap(), None);
        fs::remove_file(home.join("server.txt")).unwrap();
        fs::remove_dir(home).unwrap();
    }
}
