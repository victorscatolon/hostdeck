//! What comes from outside, broken in every way a cheap generator finds: nothing may panic or hang.
use crate::address::Target;
use crate::{CookieJar, body, sse};

const SEEDS: &[(&str, &str)] = &[
    (
        "application/json",
        r#"{"a":[1,2.50,{"b":"é\u00e9\n"}],"c":null,"d":"\ud83d\ude00"}"#,
    ),
    (
        "application/xml",
        "<?xml version='1.0'?><!DOCTYPE a [<!ENTITY x 'y'>]><a b='ç'><!-- c --><![CDATA[<]]><n:d>&#233;&amp;</n:d></a>",
    ),
    (
        "text/html",
        "<!doctype html><p class=x>olá<br><script>a<b</script><li>1<li>2</p>&eacute;",
    ),
];
const PATHS: &[&str] = &[
    "$.a[?(@.b == 'é' && length(@.b) > 1)]['x',1:5:-1]..*",
    "//a[@b='ç' and position()=last()]/n:d/text()|count(//*)",
    "$..a[?match(@.b, 'x.*')]",
];
const HEADERS: &[&str] = &[
    "id=é1; Path=/; Domain=.example.com; Max-Age=10; Expires=Wed, 21 Oct 2065 07:28:00 GMT; Secure",
    "Digest realm=\"é\\\"x\", nonce=abc, qop=\"auth,auth-int\", Basic, NTLM TlRMTVNTUA==",
];
const URLS: &[&str] = &[
    "https://u:p@[::1]:80/é/../b?c=%zz&d#e",
    "//x.com?y",
    "ws://é.com:99999/",
];
const PIECES: &[&str] = &[
    "é",
    "\"",
    "<",
    ">",
    "[",
    "]",
    "(",
    ")",
    "'",
    "\\",
    "&",
    "%",
    "\u{1F600}",
    ",",
    "=",
    ";",
    ":",
    "/",
    "?",
    "\0",
    "-",
    "@",
    "$",
];

struct Random(u64);
impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }
    fn spoil_one(&mut self, list: &[&str]) -> String {
        let at = self.below(list.len());
        self.spoil(list[at])
    }
    fn spoil(&mut self, text: &str) -> String {
        let mut chars: Vec<char> = text.chars().collect();
        for _ in 0..=self.below(4) {
            let at = self.below(chars.len());
            match self.below(4) {
                0 => chars.truncate(at),
                1 if !chars.is_empty() => {
                    chars.remove(at);
                }
                2 => {
                    let end = (at + self.below(12)).min(chars.len());
                    let copy = chars[at..end].to_vec();
                    chars.splice(at..at, copy);
                }
                _ => {
                    let piece = PIECES[self.below(PIECES.len())];
                    chars.splice(at..at, piece.chars());
                }
            }
        }
        chars.into_iter().collect()
    }
}

#[test]
fn nothing_panics() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let base = Target::parse("https://a.example.com/x/y?z", true, None).unwrap();
    let jar = CookieJar::default();
    for _ in 0..6000 {
        let (kind, text) = SEEDS[random.below(SEEDS.len())];
        let text = random.spoil(text);
        let path = random.spoil_one(PATHS);
        for filter in ["", &path, PATHS[random.below(PATHS.len())]] {
            let limit = random.below(200);
            let _ = body::render(text.as_bytes(), kind, true, filter, limit);
        }
        // The body whole, so that the path itself is what fails.
        let (kind, text) = SEEDS[random.below(SEEDS.len())];
        let _ = body::render(text.as_bytes(), kind, false, &path, 100);

        let header = random.spoil_one(HEADERS);
        jar.store_from(&base, [header.as_str()]);
        crate::auth::hostile_challenge(&header);
        let url = random.spoil_one(URLS);
        let _ = base.join(&url);
        if let Ok(mut target) = Target::parse(&url, random.below(2) == 0, None) {
            target.add_query("é", "&");
            let _ = (target.url(), target.origin(), jar.for_target(&target));
        }
        let stream = random.spoil("id: 1\r\nevent: é\ndata: a\ndata:b\r\r: c\n\n");
        let (a, b) = stream.as_bytes().split_at(random.below(stream.len()));
        let mut parser = sse::Parser::default();
        parser.push(a);
        parser.push(b);
        let _ = crate::pem::private_key(random.spoil("-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-256-CBC,DEC61BDB1721966A060FBD413CF99148\n\nAAAA\n-----END RSA PRIVATE KEY-----").as_bytes(), "x");
    }
}
