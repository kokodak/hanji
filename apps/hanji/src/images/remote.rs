use super::*;
use reqwest::{blocking::Client, redirect::Policy};

/// A network request requires a separate click on the displayed host.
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

fn fetch(url: Url) -> Option<Arc<RenderImage>> {
    let client = Client::builder()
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

#[derive(Default)]
pub(crate) struct RemoteImages(HashMap<Url, State>);

impl RemoteImages {
    pub(super) fn preview(&self, url: Url) -> Image {
        let host = url.host_str().unwrap_or_default();
        match self.0.get(&url) {
            None => Image::Message(format!("Load image from {host}"), Some(url)),
            Some(State::Loading { .. }) => {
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

    pub(crate) fn request_image(&mut self, url: Url, cx: &mut Context<Self>) {
        if !matches!(
            self.remote_images.0.get(&url),
            None | Some(State::Complete(None))
        ) {
            return;
        }
        let source = url.clone();
        let download = cx.background_executor().spawn(async move { fetch(source) });
        let key = url.clone();
        let task = cx.spawn(async move |editor, cx| {
            let data = download.await;
            let _ = editor.update(cx, |editor, cx| {
                editor.remote_images.0.insert(url, State::Complete(data));
                cx.notify();
            });
        });
        self.remote_images
            .0
            .insert(key, State::Loading { _task: task });
        cx.notify();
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
    fn requests_are_specific_to_the_url_and_failures_require_an_explicit_retry() {
        let mut images = RemoteImages::default();
        let url = destination("https://example.org/u/1?v=4#image").unwrap();
        assert_eq!(url.as_str(), "https://example.org/u/1?v=4");
        assert!(
            matches!(images.preview(url.clone()), Image::Message(text, Some(_)) if text == "Load image from example.org")
        );
        assert!(images.0.is_empty());
        images.0.insert(url.clone(), State::Complete(None));
        assert!(
            matches!(images.preview(url.clone()), Image::Message(text, Some(_)) if text == "Retry image from example.org")
        );
        let icon = decode(&include_bytes!("../../../../site/assets/hanji-icon.png")[..]).unwrap();
        images.0.insert(url.clone(), State::Complete(Some(icon)));
        assert!(matches!(images.preview(url), Image::Ready(_)));
        let other = destination("https://example.org/u/1?v=5").unwrap();
        assert!(matches!(images.preview(other), Image::Message(_, Some(_))));
    }
}
