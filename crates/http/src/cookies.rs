//! Cookies of a collection, with the rules of RFC 6265 and its successor (6265bis).
use crate::address::Target;
use hostdeck_core::api::ApiCookie;
use hostdeck_core::{Error, Result};
use std::sync::{Mutex, MutexGuard, PoisonError};

const MAX_COOKIES: usize = 3000;
const PER_DOMAIN: usize = 180;
const MAX_SIZE: usize = 4096;
/// Longest life (6265bis): 400 days.
const MAX_AGE: i64 = 400 * 24 * 3600 * 1000;

/// Cookies of a collection.
#[derive(Default)]
pub struct CookieJar {
    /// In order of creation.
    cookies: Mutex<Vec<ApiCookie>>,
}

impl CookieJar {
    pub fn new(cookies: Vec<ApiCookie>) -> Self {
        let jar = Self::default();
        jar.restore(cookies);
        jar
    }

    fn lock(&self) -> MutexGuard<'_, Vec<ApiCookie>> {
        self.cookies.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Those to send to `url`, in the order of the header.
    pub fn for_url(&self, url: &str) -> Vec<ApiCookie> {
        Target::parse(url, true, None).map_or_else(|_| Vec::new(), |t| self.for_target(&t))
    }

    pub(crate) fn for_target(&self, target: &Target) -> Vec<ApiCookie> {
        let now = now();
        let path = target.path_only();
        // As browsers do, a local server may use secure cookies without TLS.
        let safe = target.tls || target.is_loopback();
        let mut found: Vec<ApiCookie> = self
            .lock()
            .iter()
            .filter(|c| {
                (if c.host_only {
                    c.domain == target.host
                } else {
                    domain_match(&target.host, &c.domain)
                }) && path_match(path, &c.path)
                    && (!c.secure || safe)
                    && !expired(c, now)
            })
            .cloned()
            .collect();
        found.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        found
    }

    /// Reads the values of `Set-Cookie` and returns the cookies accepted, also the ones that only
    /// remove another.
    pub fn store<'a>(
        &self,
        url: &str,
        headers: impl IntoIterator<Item = &'a str>,
    ) -> Vec<ApiCookie> {
        Target::parse(url, true, None).map_or_else(|_| Vec::new(), |t| self.store_from(&t, headers))
    }

    pub(crate) fn store_from<'a>(
        &self,
        target: &Target,
        headers: impl IntoIterator<Item = &'a str>,
    ) -> Vec<ApiCookie> {
        let accepted: Vec<ApiCookie> = headers
            .into_iter()
            .filter_map(|h| parse(h, target))
            .filter(|c| {
                // Without TLS, a secure cookie cannot be replaced.
                target.tls
                    || c.secure
                    || !self.lock().iter().any(|old| {
                        old.secure
                            && old.name == c.name
                            && (domain_match(&old.domain, &c.domain)
                                || domain_match(&c.domain, &old.domain))
                            && path_match(&c.path, &old.path)
                    })
            })
            .collect();
        for cookie in &accepted {
            self.put(cookie.clone());
        }
        accepted
    }

    fn put(&self, cookie: ApiCookie) {
        let now = now();
        let mut cookies = self.lock();
        let place = cookies.iter().position(|c| same(c, &cookie));
        if expired(&cookie, now) {
            if let Some(i) = place {
                cookies.remove(i);
            }
            return;
        }
        match place {
            Some(i) => cookies[i] = cookie,
            None => {
                cookies.retain(|c| !expired(c, now));
                let of_domain = |c: &ApiCookie| c.domain == cookie.domain;
                if cookies.iter().filter(|c| of_domain(c)).count() >= PER_DOMAIN
                    && let Some(oldest) = cookies.iter().position(of_domain)
                {
                    cookies.remove(oldest);
                }
                if cookies.len() >= MAX_COOKIES {
                    cookies.remove(0);
                }
                cookies.push(cookie);
            }
        }
    }

    pub fn list(&self) -> Vec<ApiCookie> {
        let now = now();
        let mut cookies = self.lock();
        cookies.retain(|c| !expired(c, now));
        cookies.clone()
    }

    /// Written by the user or by a script. Replaces the one with the same name, domain and path.
    pub fn set(&self, mut cookie: ApiCookie) -> Result<()> {
        cookie.name = cookie.name.trim().to_owned();
        cookie.value = cookie.value.trim().to_owned();
        let domain = cookie.domain.trim().trim_start_matches('.');
        if domain.is_empty() {
            return Err(Error::invalid("the cookie has no domain"));
        }
        cookie.domain = Target::parse(domain, true, None)
            .map_err(|_| Error::invalid("invalid domain of a cookie"))?
            .host;
        if !cookie.path.starts_with('/') {
            cookie.path = "/".into();
        }
        let invalid = |s: &str| s.chars().any(|c| c.is_control() || c == ';');
        if cookie.name.is_empty()
            || cookie.name.contains('=')
            || invalid(&cookie.name)
            || invalid(&cookie.value)
            || invalid(&cookie.path)
        {
            return Err(Error::invalid("invalid name or value of a cookie"));
        }
        if !cookie.host_only && (is_ip(&cookie.domain) || is_public_suffix(&cookie.domain)) {
            cookie.host_only = true;
        }
        self.put(cookie);
        Ok(())
    }

    pub fn remove(&self, cookie: &ApiCookie) {
        self.lock().retain(|c| !same(c, cookie));
    }

    pub fn clear(&self) {
        self.lock().clear();
    }

    /// To save. Session cookies are included.
    pub fn snapshot(&self) -> Vec<ApiCookie> {
        self.list()
    }

    pub fn restore(&self, cookies: Vec<ApiCookie>) {
        self.clear();
        for cookie in cookies {
            // One that is not valid anymore is left out.
            let _ = self.set(cookie);
        }
    }
}

fn now() -> i64 {
    i64::try_from(crate::now()).unwrap_or(i64::MAX)
}

fn expired(cookie: &ApiCookie, now: i64) -> bool {
    cookie.expires.is_some_and(|at| at <= now)
}

fn same(a: &ApiCookie, b: &ApiCookie) -> bool {
    a.name == b.name
        && a.domain.trim_start_matches('.') == b.domain.trim_start_matches('.')
        && a.path == b.path
}

fn is_ip(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok()
}

fn is_public_suffix(domain: &str) -> bool {
    psl::suffix(domain.as_bytes())
        .is_some_and(|s| s.is_known() && s.as_bytes().len() == domain.len())
}

fn domain_match(host: &str, domain: &str) -> bool {
    host == domain
        || (!is_ip(host)
            && host
                .strip_suffix(domain)
                .is_some_and(|start| start.ends_with('.')))
}

fn path_match(path: &str, cookie: &str) -> bool {
    path.strip_prefix(cookie)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/') || cookie.ends_with('/'))
}

fn default_path(path: &str) -> &str {
    match path.rfind('/') {
        None | Some(0) => "/",
        Some(end) => &path[..end],
    }
}

fn parse(header: &str, target: &Target) -> Option<ApiCookie> {
    let mut parts = header.split(';');
    let pair = parts.next()?;
    let (name, value) = pair.split_once('=').unwrap_or(("", pair));
    let (name, value) = (name.trim(), value.trim());
    if (name.is_empty() && value.is_empty())
        || name.len() + value.len() > MAX_SIZE
        || pair.chars().any(|c| c.is_control() && c != '\t')
    {
        return None;
    }
    let mut cookie = ApiCookie {
        name: name.to_owned(),
        value: value.to_owned(),
        domain: target.host.clone(),
        path: default_path(target.path_only()).to_owned(),
        host_only: true,
        ..ApiCookie::default()
    };
    let mut max_age = None;
    let mut own_path = false;
    for part in parts {
        let (key, value) = part.split_once('=').unwrap_or((part, ""));
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "expires" => {
                if let Some(at) = parse_date(value) {
                    cookie.expires = Some(at);
                }
            }
            "max-age" => {
                let digits = value.strip_prefix('-').unwrap_or(value);
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    max_age = Some(if value.starts_with('-') {
                        0
                    } else {
                        value.parse::<i64>().unwrap_or(i64::MAX)
                    });
                }
            }
            "domain" => {
                let domain = value.strip_prefix('.').unwrap_or(value);
                if domain.is_empty() {
                    continue;
                }
                let domain = Target::parse(domain, true, None).ok()?.host;
                if is_public_suffix(&domain) || domain == "localhost" {
                    // Only for the host itself, if it is the suffix.
                    if domain != target.host {
                        return None;
                    }
                    continue;
                }
                if !domain_match(&target.host, &domain) {
                    return None;
                }
                cookie.host_only = is_ip(&domain);
                cookie.domain = domain;
            }
            "path" => {
                own_path = value.starts_with('/');
                cookie.path = if own_path {
                    value.to_owned()
                } else {
                    default_path(target.path_only()).to_owned()
                };
            }
            "secure" => cookie.secure = true,
            "httponly" => cookie.http_only = true,
            "samesite" => {
                cookie.same_site = ["Strict", "Lax", "None"]
                    .into_iter()
                    .find(|s| s.eq_ignore_ascii_case(value))
                    .map(str::to_owned);
            }
            _ => {}
        }
    }
    let now = now();
    if let Some(seconds) = max_age {
        cookie.expires = Some(if seconds == 0 {
            0
        } else {
            now.saturating_add(seconds.saturating_mul(1000))
        });
    }
    cookie.expires = cookie.expires.map(|at| at.min(now.saturating_add(MAX_AGE)));
    if cookie.secure && !target.tls && !target.is_loopback() {
        return None;
    }
    let lower = cookie.name.to_ascii_lowercase();
    if lower.starts_with("__secure-") && !cookie.secure {
        return None;
    }
    if lower.starts_with("__host-")
        && !(cookie.secure && cookie.host_only && own_path && cookie.path == "/")
    {
        return None;
    }
    Some(cookie)
}

/// Tolerant algorithm of RFC 6265, 5.1.1. In milliseconds since 1970.
fn parse_date(text: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let (mut time, mut day, mut month, mut year) = (None, None, None, None);
    let separator = |c: char| !(c.is_ascii_alphanumeric() || c == ':');
    for token in text.split(separator).filter(|t| !t.is_empty()) {
        if time.is_none() && token.contains(':') {
            let mut parts = token.splitn(3, ':').map(|p| {
                let digits = p.len() - p.trim_start_matches(|c: char| c.is_ascii_digit()).len();
                p[..digits].parse::<i64>().ok().filter(|_| digits <= 2)
            });
            if let (Some(Some(h)), Some(Some(m)), Some(Some(s))) =
                (parts.next(), parts.next(), parts.next())
            {
                time = Some((h, m, s));
                continue;
            }
        }
        let digits = token.len() - token.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let number = token[..digits].parse::<i64>().ok();
        if day.is_none() && matches!(digits, 1 | 2) {
            day = number;
        } else if let (None, Some(name)) = (month, token.get(..3))
            && let Some(i) = MONTHS.iter().position(|m| m.eq_ignore_ascii_case(name))
        {
            month = Some(i as i64 + 1);
        } else if year.is_none() && matches!(digits, 2 | 4) {
            year = number.map(|y| match y {
                0..=69 => y + 2000,
                70..=99 => y + 1900,
                _ => y,
            });
        }
    }
    let ((h, m, s), day, month, year) = (time?, day?, month?, year?);
    if !(1..=31).contains(&day) || year < 1601 || h > 23 || m > 59 || s > 59 {
        return None;
    }
    Some((crate::date::days(year, month, day) * 86400 + h * 3600 + m * 60 + s) * 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(jar: &CookieJar, url: &str) -> Vec<String> {
        jar.for_url(url).into_iter().map(|c| c.name).collect()
    }

    #[test]
    fn domains_and_paths() {
        let jar = CookieJar::default();
        jar.store(
            "https://www.example.com/a/b?x=/y/",
            [
                "host=1",
                "all=1; Domain=.Example.com; Path=/",
                "deep=1; path=/a/b/c",
                "other=1; domain=other.com",
                "sub=1; domain=x.www.example.com",
                "tld=1; domain=com",
                "uk=1; Domain=co.uk",
            ],
        );
        assert_eq!(names(&jar, "https://www.example.com/a/x"), ["host", "all"]);
        assert_eq!(
            names(&jar, "https://www.example.com/a/b/c/d"),
            ["deep", "host", "all"]
        );
        assert_eq!(names(&jar, "https://www.example.com/ab"), ["all"]);
        assert_eq!(names(&jar, "https://example.com/a"), ["all"]);
        assert_eq!(names(&jar, "https://badexample.com/"), [""; 0]);
        // Private suffixes count: one user of github.io cannot reach another.
        assert!(
            jar.store("https://me.github.io/", ["a=1; domain=github.io"])
                .is_empty()
        );
        assert!(jar.store("http://1.2.3.4/", ["a=1; domain=3.4"]).is_empty());
        let own = jar.store("http://1.2.3.4/", ["a=1; domain=1.2.3.4"]);
        assert!(own[0].host_only);
    }

    #[test]
    fn secure_and_prefixes() {
        let jar = CookieJar::default();
        let https = "https://a.example/";
        let http = "http://a.example/";
        jar.store(https, ["s=1; Secure; HttpOnly; SameSite=lax"]);
        assert_eq!(names(&jar, http), [""; 0]);
        assert_eq!(names(&jar, https), ["s"]);
        assert_eq!(jar.list()[0].same_site.as_deref(), Some("Lax"));
        assert!(jar.store(http, ["s=2"]).is_empty());
        assert!(jar.store(http, ["t=2; secure"]).is_empty());
        assert!(jar.store(https, ["__Host-a=1; secure"]).is_empty());
        assert_eq!(jar.store(https, ["__Host-a=1; secure; path=/"]).len(), 1);
        assert!(jar.store(https, ["__Secure-a=1"]).is_empty());
        jar.store("http://localhost:3000/", ["l=1; secure"]);
        assert_eq!(names(&jar, "http://localhost:8080/"), ["l"]);
    }

    #[test]
    fn expiry() {
        let jar = CookieJar::default();
        let url = "http://a.example/";
        jar.store(
            url,
            [
                "a=1; Max-Age=100",
                "b=1; expires=Wed, 09 Jun 2100 10:18:14 GMT",
            ],
        );
        let limit = now() + MAX_AGE + 1000;
        assert!(jar.list().iter().all(|c| c.expires.unwrap() <= limit));
        jar.store(url, ["a=2; expires=Thu, 01 Jan 1970 00:00:00 GMT"]);
        assert_eq!(names(&jar, url), ["b"]);
        // Max-Age wins over Expires.
        jar.store(
            url,
            ["b=2; max-age=0; expires=Wed, 09 Jun 2100 10:18:14 GMT"],
        );
        assert!(jar.list().is_empty());
    }

    #[test]
    fn dates() {
        for text in [
            "Sun, 06 Nov 1994 08:49:37 GMT",
            "Sunday, 06-Nov-94 08:49:37 GMT",
            "Sun Nov  6 08:49:37 1994",
        ] {
            assert_eq!(parse_date(text), Some(784_111_777_000), "{text}");
        }
        assert_eq!(parse_date("Sun, 06 Nov 1994"), None);
        assert_eq!(parse_date("Sun, 06 Nov 1994 25:00:00"), None);
    }

    #[test]
    fn edited_by_hand_and_saved() {
        let jar = CookieJar::default();
        let cookie = |name: &str, domain: &str| ApiCookie {
            name: name.into(),
            value: "v".into(),
            domain: domain.into(),
            ..ApiCookie::default()
        };
        jar.set(cookie("a", ".Example.com")).unwrap();
        assert_eq!(names(&jar, "https://x.example.com/z"), ["a"]);
        jar.set(cookie("b", "com")).unwrap();
        assert!(jar.list()[1].host_only);
        assert!(jar.set(cookie("", "a.com")).is_err());
        assert!(jar.set(cookie("a\r\nX: 1", "a.com")).is_err());
        assert!(jar.set(cookie("a;b", "a.com")).is_err());
        let copy = CookieJar::new(jar.snapshot());
        assert_eq!(copy.list(), jar.list());
        copy.remove(&cookie("b", "com"));
        // The path was filled in.
        assert_eq!(copy.list().len(), 2);
        copy.remove(&copy.list()[1]);
        assert_eq!(copy.list().len(), 1);
    }

    #[test]
    fn limits() {
        let jar = CookieJar::default();
        for i in 0..300 {
            jar.store("http://a.example/", [&*format!("c{i}=1")]);
        }
        assert_eq!(jar.list().len(), PER_DOMAIN);
        assert_eq!(jar.list()[0].name, "c120");
        assert!(
            jar.store("http://a.example/", [&*format!("a={}", "x".repeat(5000))])
                .is_empty()
        );
    }
}
