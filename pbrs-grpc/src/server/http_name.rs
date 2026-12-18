//! Borrow process-lifetime HTTP names and own the rest.

use std::borrow::Cow;

pub(crate) type HttpStr = Cow<'static, str>;

const _: () = {
    assert!(std::mem::size_of::<HttpStr>() == std::mem::size_of::<String>());
    assert!(std::mem::size_of::<Option<HttpStr>>() == std::mem::size_of::<Option<String>>());
};

#[inline]
pub(crate) fn from_scheme(scheme: &str) -> HttpStr {
    match scheme {
        "http" => Cow::Borrowed("http"),
        "https" => Cow::Borrowed("https"),
        other => Cow::Owned(other.to_owned()),
    }
}

/// `cached` is the process-lifetime copy of `name`, when one exists.
#[inline]
pub(crate) fn adopt(name: &str, cached: Option<&'static str>) -> HttpStr {
    match cached {
        Some(value) => Cow::Borrowed(value),
        None => Cow::Owned(name.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "HTTP name ownership regression")]
    use super::{HttpStr, adopt, from_scheme};

    #[test]
    fn cached_names_and_common_schemes_borrow_storage() {
        for name in ["/svc/method", "a", "example.test"] {
            assert!(matches!(adopt(name, Some(name)), HttpStr::Borrowed(_)));
            assert!(matches!(adopt(name, None), HttpStr::Owned(_)));
        }
        assert!(matches!(from_scheme("http"), HttpStr::Borrowed("http")));
        assert!(matches!(from_scheme("https"), HttpStr::Borrowed("https")));
        assert!(matches!(from_scheme("custom"), HttpStr::Owned(_)));
    }

    #[test]
    fn owned_static_and_empty_names_survive_clone_and_consumption() {
        let mut reserved_name = String::with_capacity(64);
        reserved_name.push_str("example.test");
        for name in [
            HttpStr::Borrowed("/svc/method"),
            adopt("example.test", None),
            HttpStr::Owned(String::new()),
            HttpStr::Owned(String::with_capacity(16)),
            HttpStr::Owned(reserved_name),
        ] {
            let expected = name.as_ref().to_owned();
            let cloned = name.clone();
            assert_eq!(name.into_owned(), expected);
            assert_eq!(cloned.into_owned(), expected);
        }
    }

    #[test]
    fn owned_name_can_be_shared_and_transferred_between_threads() {
        let name = adopt("example.test", None);
        std::thread::scope(|scope| {
            scope.spawn(|| assert_eq!(name, "example.test"));
            scope.spawn(|| assert_eq!(name, "example.test"));
        });
        let result = std::thread::spawn(move || name);
        assert_eq!(result.join().expect("name consumer"), "example.test");
    }
}
