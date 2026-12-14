use super::*;
use reqwest::{blocking::Client, redirect::Policy};

use std::net::{IpAddr, ToSocketAddrs};

const MAX_IN_FLIGHT: usize = 4;

pub(super) fn destination(text: &str) -> Option<Url> {
    let mut url = Url::parse(text).ok()?;
    let domain = url.domain()?.trim_end_matches('.');
    if url.scheme() != "https"
        || !text.get(..8)?.eq_ignore_ascii_case("https://")
        || text.contains('\\')
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || !domain.contains('.')
        || domain.ends_with(".localhost")
        || domain.ends_with(".local")
    {
        return None;
    }
    url.set_fragment(None);
    Some(url)
}

fn public_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && !matches!(
                    ip.octets(),
                    [0 | 224.., ..] | [100, 64..=127, ..] | [192, 0, 0, _] | [198, 18..=19, ..]
                )
        }
        IpAddr::V6(ip) => {
            matches!(ip.segments()[0], 0x2000..=0x3fff)
                && !matches!(
                    ip.segments(),
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..]
                )
        }
    }
}

fn fetch(url: Url) -> Option<Arc<RenderImage>> {
    let host = url.domain()?;
    // Pin the checked addresses so a second DNS lookup cannot redirect a request locally.
    let addresses: Vec<_> = (host, 443)
        .to_socket_addrs()
        .ok()?
        .filter(|addr| public_address(addr.ip()))
        .collect();
    if addresses.is_empty() {
        return None;
    }
    let client = Client::builder()
        .no_proxy()
        .resolve_to_addrs(host, &addresses)
        .https_only(true)
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("Hanji/", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()?;
    let response = client.get(url).send().ok()?;
    if !response.status().is_success() || response.content_length().is_some_and(|n| n > MAX_BYTES) {
        return None;
    }
    decode(response)
}

enum State {
    Loading { _task: gpui::Task<()> },
    Complete(Option<Arc<RenderImage>>),
}

pub(crate) struct RemoteImages {
    entries: HashMap<Url, State>,
    fetch: fn(Url) -> Option<Arc<RenderImage>>,
}

impl Default for RemoteImages {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            fetch,
        }
    }
}

impl RemoteImages {
    #[cfg(test)]
    pub(crate) fn fixture() -> Self {
        Self {
            fetch: |url| {
                assert_eq!(url.domain(), Some("example.org"));
                decode(&include_bytes!("../../../../site/assets/hanji-icon.png")[..])
            },
            ..Self::default()
        }
    }

    pub(super) fn preview(&self, url: Url) -> Image {
        let host = url.host_str().unwrap_or_default();
        match self.entries.get(&url) {
            None | Some(State::Loading { .. }) => {
                Image::Message(format!("Loading image from {host}…"), None)
            }
            Some(State::Complete(Some(data))) => Image::Ready(data.clone()),
            Some(State::Complete(None)) => {
                Image::Message(format!("Retry image from {host}"), Some(url))
            }
        }
    }
}

impl Hanji {
    pub(crate) fn image_request_at(&self, position: gpui::Point<Pixels>) -> Option<Url> {
        self.last_images
            .iter()
            .find(|hit| bounds_contains_point(hit.bounds, position))?
            .request
            .clone()
    }

    pub(crate) fn retry_image(&mut self, url: Url, cx: &mut Context<Self>) {
        if matches!(
            self.remote_images.entries.get(&url),
            Some(State::Complete(None))
        ) {
            self.remote_images.entries.remove(&url);
            cx.notify();
        }
    }

    pub(super) fn load_remote_images(
        &mut self,
        sources: &[(usize, Source)],
        cx: &mut Context<Self>,
    ) {
        let mut active = self
            .remote_images
            .entries
            .values()
            .filter(|entry| matches!(entry, State::Loading { .. }))
            .count();
        for (_, source) in sources {
            if active >= MAX_IN_FLIGHT {
                break;
            }
            if let Source::Remote(url) = source
                && !self.remote_images.entries.contains_key(url)
            {
                self.request_image(url.clone(), cx);
                active += 1;
            }
        }
    }

    fn request_image(&mut self, url: Url, cx: &mut Context<Self>) {
        let source = url.clone();
        let fetch = self.remote_images.fetch;
        let download = cx.background_executor().spawn(async move { fetch(source) });
        let key = url.clone();
        let task = cx.spawn(async move |editor, cx| {
            let data = download.await;
            let _ = editor.update(cx, |editor, cx| {
                editor
                    .remote_images
                    .entries
                    .insert(url, State::Complete(data));
                cx.notify();
            });
        });
        self.remote_images
            .entries
            .insert(key, State::Loading { _task: task });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_unsupported_hosts_schemes_and_embedded_credentials() {
        for text in [
            "http://example.org/pic",
            "https://localhost/pic",
            "https://printer.local./a",
            "https://127.0.0.1/a",
            "https://[::1]/a",
            "https://name:secret@example.org/a",
            "https://example.org:8080/a",
            "file:///tmp/a.png",
            "data:image/png;base64,AAAA",
            "//example.org/image",
        ] {
            assert!(destination(text).is_none(), "{text}");
        }
    }

    #[test]
    fn automatic_requests_exclude_non_public_addresses() {
        for address in [
            "127.0.0.1",
            "10.1.2.3",
            "169.254.169.254",
            "100.64.0.1",
            "192.168.0.1",
            "::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "fe80::1",
            "2002:7f00:1::",
        ] {
            assert!(!public_address(address.parse().unwrap()), "{address}");
        }
        for address in ["1.1.1.1", "2606:4700:4700::1111"] {
            assert!(public_address(address.parse().unwrap()), "{address}");
        }
    }

    #[test]
    fn requests_are_specific_to_the_url_and_failures_require_an_explicit_retry() {
        let mut images = RemoteImages::default();
        let url = destination("https://example.org/u/1?v=4#image").unwrap();
        assert_eq!(url.as_str(), "https://example.org/u/1?v=4");
        assert!(
            matches!(images.preview(url.clone()), Image::Message(text, None) if text == "Loading image from example.org…")
        );
        assert!(images.entries.is_empty());
        images.entries.insert(url.clone(), State::Complete(None));
        assert!(
            matches!(images.preview(url.clone()), Image::Message(text, Some(_)) if text == "Retry image from example.org")
        );
        let icon = decode(&include_bytes!("../../../../site/assets/hanji-icon.png")[..]).unwrap();
        images
            .entries
            .insert(url.clone(), State::Complete(Some(icon)));
        assert!(matches!(images.preview(url), Image::Ready(_)));
        let other = destination("https://example.org/u/1?v=5").unwrap();
        assert!(matches!(images.preview(other), Image::Message(_, None)));
    }
}
