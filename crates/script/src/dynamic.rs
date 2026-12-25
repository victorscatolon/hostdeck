//! Postman's dynamic variables (`{{$guid}}`, `{{$randomEmail}}`...), for requests and scripts. The
//! kinds of value are Postman's; the lists of words are ours, and short.
use std::time::{SystemTime, UNIX_EPOCH};

const FIRST: &[&str] = &[
    "Ada", "Alan", "Bruno", "Clara", "Daniel", "Elena", "Felix", "Grace", "Hugo", "Iris", "Jonas",
    "Karen", "Liam", "Marta", "Nina", "Oscar", "Paula", "Quinn", "Rosa", "Simon", "Teresa",
    "Victor", "Wendy", "Yara",
];
const LAST: &[&str] = &[
    "Almeida", "Baker", "Costa", "Dawson", "Evans", "Fischer", "Garcia", "Hansen", "Ito", "Jensen",
    "Keller", "Lopez", "Moreau", "Novak", "Olsen", "Pereira", "Quigley", "Rossi", "Silva",
    "Turner", "Ueda", "Vargas", "Weber", "Young",
];
const CITIES: &[&str] = &[
    "Port Alma",
    "New Harrow",
    "East Linden",
    "Westbrook",
    "Lake Orin",
    "North Vale",
    "Southmere",
    "Fairhaven",
    "Greenford",
    "Millstone",
    "Oakridge",
    "Riverton",
];
const STREETS: &[&str] = &[
    "Maple", "Cedar", "Harbor", "Hill", "Station", "Mill", "Park", "Orchard", "River", "Spring",
];
const STREET_KINDS: &[&str] = &["Street", "Avenue", "Road", "Lane", "Drive", "Square", "Way"];
const COUNTRIES: &[(&str, &str)] = &[
    ("Argentina", "AR"),
    ("Australia", "AU"),
    ("Brazil", "BR"),
    ("Canada", "CA"),
    ("Chile", "CL"),
    ("Denmark", "DK"),
    ("Egypt", "EG"),
    ("Finland", "FI"),
    ("France", "FR"),
    ("Germany", "DE"),
    ("India", "IN"),
    ("Ireland", "IE"),
    ("Italy", "IT"),
    ("Japan", "JP"),
    ("Kenya", "KE"),
    ("Mexico", "MX"),
    ("Netherlands", "NL"),
    ("Norway", "NO"),
    ("Portugal", "PT"),
    ("Spain", "ES"),
    ("Sweden", "SE"),
    ("Uruguay", "UY"),
];
const LOCALES: &[&str] = &[
    "ar", "bg", "ca", "cs", "da", "de", "el", "en", "es", "fi", "fr", "he", "hi", "hu", "id", "it",
    "ja", "ko", "nl", "no", "pl", "pt", "ro", "ru", "sv", "th", "tr", "uk", "vi", "zh",
];
const DIRECTORIES: &[&str] = &[
    "/bin",
    "/etc",
    "/home/user",
    "/lib",
    "/media",
    "/mnt",
    "/opt/bin",
    "/srv",
    "/tmp",
    "/usr/bin",
    "/usr/local/src",
    "/usr/share",
    "/var/log",
    "/var/spool",
];
const COLORS: &[&str] = &[
    "red", "green", "blue", "yellow", "purple", "teal", "orange", "indigo", "olive", "silver",
    "white", "black",
];
const DEPARTMENTS: &[&str] = &[
    "Books",
    "Movies",
    "Music",
    "Games",
    "Electronics",
    "Computers",
    "Home",
    "Garden",
    "Tools",
    "Grocery",
    "Health",
    "Toys",
    "Clothing",
    "Shoes",
    "Jewelery",
    "Sports",
];
const PRODUCT_ADJECTIVES: &[&str] = &[
    "Small",
    "Ergonomic",
    "Rustic",
    "Sleek",
    "Practical",
    "Refined",
    "Handmade",
    "Tasty",
    "Generic",
    "Incredible",
];
const MATERIALS: &[&str] = &[
    "Steel", "Wooden", "Concrete", "Plastic", "Cotton", "Granite", "Rubber", "Metal", "Soft",
    "Fresh",
];
const PRODUCTS: &[&str] = &[
    "Chair", "Car", "Computer", "Keyboard", "Mouse", "Bike", "Ball", "Gloves", "Pants", "Shirt",
    "Table", "Shoes", "Hat", "Towels", "Soap",
];
const COMPANY_SUFFIXES: &[&str] = &["Inc", "LLC", "Group", "and Sons"];
const CATCH_ADJECTIVES: &[&str] = &[
    "Adaptive",
    "Balanced",
    "Centralized",
    "Distributed",
    "Expanded",
    "Focused",
    "Integrated",
    "Networked",
    "Open-source",
    "Secured",
];
const CATCH_DESCRIPTORS: &[&str] = &[
    "24 hour",
    "asynchronous",
    "client-driven",
    "explicit",
    "high-level",
    "local",
    "modular",
    "real-time",
    "responsive",
    "stable",
];
const CATCH_NOUNS: &[&str] = &[
    "ability",
    "archive",
    "circuit",
    "database",
    "framework",
    "interface",
    "matrix",
    "protocol",
    "service-desk",
    "toolset",
];
const BS_VERBS: &[&str] = &[
    "implement",
    "integrate",
    "streamline",
    "optimize",
    "evolve",
    "transform",
    "embrace",
    "enable",
    "orchestrate",
    "leverage",
];
const BS_ADJECTIVES: &[&str] = &[
    "clicks-and-mortar",
    "scalable",
    "end-to-end",
    "robust",
    "seamless",
    "one-to-one",
    "global",
    "open-source",
    "wireless",
    "dynamic",
];
const BS_NOUNS: &[&str] = &[
    "synergies",
    "paradigms",
    "markets",
    "partnerships",
    "platforms",
    "channels",
    "communities",
    "solutions",
    "networks",
    "metrics",
];
const COLUMNS: &[&str] = &[
    "id",
    "title",
    "name",
    "email",
    "phone",
    "token",
    "group",
    "category",
    "password",
    "comment",
    "avatar",
    "status",
    "createdAt",
    "updatedAt",
];
const COLUMN_TYPES: &[&str] = &[
    "int",
    "varchar",
    "text",
    "date",
    "datetime",
    "tinyint",
    "time",
    "timestamp",
    "smallint",
    "bigint",
    "decimal",
    "float",
    "double",
    "boolean",
    "enum",
    "blob",
    "point",
];
const COLLATIONS: &[&str] = &[
    "utf8_unicode_ci",
    "utf8_general_ci",
    "utf8_bin",
    "ascii_bin",
    "ascii_general_ci",
    "cp1250_bin",
    "cp1250_general_ci",
];
const ENGINES: &[&str] = &["InnoDB", "MyISAM", "MEMORY", "CSV", "BLACKHOLE", "ARCHIVE"];
const MONTHS: &[&str] = &[
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
/// Starts on the day of 1970-01-01.
const WEEKDAYS: &[&str] = &[
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
];
const ACCOUNTS: &[&str] = &[
    "Checking",
    "Savings",
    "Money Market",
    "Investment",
    "Home Loan",
    "Credit Card",
    "Auto Loan",
    "Personal Loan",
];
const TRANSACTIONS: &[&str] = &["deposit", "withdrawal", "payment", "invoice"];
const CURRENCIES: &[(&str, &str, &str)] = &[
    ("USD", "US Dollar", "$"),
    ("EUR", "Euro", "\u{20ac}"),
    ("GBP", "Pound Sterling", "\u{a3}"),
    ("BRL", "Brazilian Real", "R$"),
    ("JPY", "Yen", "\u{a5}"),
    ("CHF", "Swiss Franc", "CHF"),
    ("SEK", "Swedish Krona", "kr"),
    ("PLN", "Zloty", "z\u{142}"),
    ("INR", "Indian Rupee", "\u{20b9}"),
    ("KRW", "Won", "\u{20a9}"),
];
const ABBREVIATIONS: &[&str] = &[
    "TCP", "HTTP", "SDD", "RAM", "GB", "CSS", "SSL", "AGP", "SQL", "FTP", "PCI", "AI", "ADP",
    "RSS", "XML", "EXE", "COM", "HDD", "THX", "SMTP", "SMS", "USB", "PNG", "SAS", "IB", "SCSI",
    "JSON",
];
const HACKER_ADJECTIVES: &[&str] = &[
    "auxiliary",
    "primary",
    "back-end",
    "digital",
    "open-source",
    "virtual",
    "cross-platform",
    "redundant",
    "online",
    "haptic",
    "multi-byte",
    "wireless",
    "optical",
    "solid state",
    "mobile",
];
const HACKER_NOUNS: &[&str] = &[
    "driver",
    "protocol",
    "bandwidth",
    "panel",
    "microchip",
    "program",
    "port",
    "card",
    "array",
    "interface",
    "system",
    "sensor",
    "firewall",
    "hard drive",
    "pixel",
    "alarm",
    "feed",
    "monitor",
];
const HACKER_VERBS: &[&str] = &[
    "back up",
    "bypass",
    "hack",
    "override",
    "compress",
    "copy",
    "navigate",
    "index",
    "connect",
    "generate",
    "quantify",
    "calculate",
    "synthesize",
    "transmit",
    "program",
    "parse",
];
const HACKER_INGVERBS: &[&str] = &[
    "backing up",
    "bypassing",
    "hacking",
    "overriding",
    "compressing",
    "copying",
    "navigating",
    "indexing",
    "connecting",
    "generating",
    "quantifying",
    "calculating",
    "synthesizing",
    "transmitting",
    "programming",
    "parsing",
];
const PROVIDERS: &[&str] = &["gmail.com", "yahoo.com", "hotmail.com"];
const SUFFIXES: &[&str] = &["com", "net", "org", "info", "biz", "name"];
const DOMAIN_WORDS: &[&str] = &[
    "amber", "birch", "comet", "delta", "ember", "falcon", "granite", "harbor", "indigo",
    "juniper", "lagoon", "meadow", "nimbus", "onyx", "pebble", "quartz",
];
const AGENTS: &[&str] = &[
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.6 Safari/605.1.15",
    "Mozilla/5.0 (X11; Linux x86_64; rv:142.0) Gecko/20100101 Firefox/142.0",
    "Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.6 Mobile/15E148 Safari/604.1",
];
const LOREM: &[&str] = &[
    "alias",
    "aut",
    "consequatur",
    "dolor",
    "dolores",
    "ducimus",
    "eius",
    "enim",
    "esse",
    "est",
    "et",
    "eum",
    "facere",
    "fugit",
    "illum",
    "in",
    "ipsum",
    "iste",
    "itaque",
    "laborum",
    "magni",
    "modi",
    "nemo",
    "nihil",
    "non",
    "odit",
    "officia",
    "omnis",
    "optio",
    "quae",
    "quia",
    "quo",
    "ratione",
    "rerum",
    "saepe",
    "sed",
    "sit",
    "sunt",
    "tempora",
    "ullam",
    "ut",
    "velit",
    "vero",
    "voluptas",
];
const NAME_PREFIXES: &[&str] = &["Mr.", "Mrs.", "Ms.", "Miss", "Dr."];
const NAME_SUFFIXES: &[&str] = &[
    "Jr.", "Sr.", "I", "II", "III", "IV", "V", "MD", "DDS", "PhD", "DVM",
];
const JOB_DESCRIPTORS: &[&str] = &[
    "Lead",
    "Senior",
    "Direct",
    "Corporate",
    "Dynamic",
    "Future",
    "Product",
    "National",
    "Regional",
    "Central",
    "Global",
    "Customer",
    "Principal",
    "Chief",
    "Junior",
];
const JOB_AREAS: &[&str] = &[
    "Solutions",
    "Program",
    "Brand",
    "Security",
    "Research",
    "Marketing",
    "Quality",
    "Operations",
    "Data",
    "Web",
    "Markets",
    "Accounts",
    "Usability",
    "Infrastructure",
    "Communications",
];
const JOB_TYPES: &[&str] = &[
    "Supervisor",
    "Associate",
    "Executive",
    "Officer",
    "Manager",
    "Engineer",
    "Specialist",
    "Director",
    "Coordinator",
    "Administrator",
    "Architect",
    "Analyst",
    "Designer",
    "Developer",
];
/// Kind of file, MIME type and extension. The first ones are the common ones.
const FILES: &[(&str, &str, &str)] = &[
    ("audio", "audio/mpeg", "mp3"),
    ("audio", "audio/x-wav", "wav"),
    ("video", "video/mp4", "mp4"),
    ("video", "video/mpeg", "mpeg"),
    ("image", "image/png", "png"),
    ("image", "image/jpeg", "jpg"),
    ("image", "image/gif", "gif"),
    ("text", "text/html", "html"),
    ("application", "application/pdf", "pdf"),
    ("text", "text/css", "css"),
    ("text", "text/csv", "csv"),
    ("application", "application/json", "json"),
    ("application", "application/zip", "zip"),
    ("application", "application/xml", "xml"),
    ("font", "font/woff2", "woff2"),
    ("model", "model/vrml", "wrl"),
    ("image", "image/svg+xml", "svg"),
];
const COMMON_FILES: usize = 9;

fn bits() -> u64 {
    let mut bytes = [0; 8];
    // Without a source of random numbers nothing else in the app works either.
    let _ = getrandom::fill(&mut bytes);
    u64::from_le_bytes(bytes)
}
/// Both ends included. The bias of the remainder does not matter for sample data.
fn number(min: u64, max: u64) -> u64 {
    min + bits() % (max - min + 1)
}
fn at<T: Copy>(list: &[T]) -> T {
    list[number(0, list.len() as u64 - 1) as usize]
}
fn pick(list: &[&str]) -> String {
    at(list).to_owned()
}
fn text(alphabet: &str, len: u64) -> String {
    let alphabet = alphabet.as_bytes();
    (0..len).map(|_| char::from(at(alphabet))).collect()
}
const DIGITS: &str = "0123456789";
const HEX: &str = "0123456789abcdef";
const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";

fn uuid() -> String {
    let id = (u128::from(bits()) << 64) | u128::from(bits());
    let id = (id & !(0xf << 76) & !(0x3 << 62)) | (0x4 << 76) | (0x2 << 62);
    let s = format!("{id:032x}");
    [&s[..8], &s[8..12], &s[12..16], &s[16..20], &s[20..]].join("-")
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    u64::try_from(since.unwrap_or_default().as_millis()).unwrap_or(0)
}
/// Year, month and day of a number of days since 1970 (Howard Hinnant's algorithm).
fn civil(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + z / 146_097 * 400 + u64::from(month <= 2);
    (year, month, doy - (153 * mp + 2) / 5 + 1)
}
fn iso(ms: u64) -> String {
    let (y, m, d) = civil(ms / 86_400_000);
    let s = ms / 1000 % 86_400;
    let (h, min, s) = (s / 3600, s / 60 % 60, s % 60);
    format!(
        "{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}.{:03}Z",
        ms % 1000
    )
}
/// As JavaScript writes a `Date`, in UTC.
fn date(ms: u64) -> String {
    let days = ms / 86_400_000;
    let (y, m, d) = civil(days);
    let weekday = &WEEKDAYS[(days % 7) as usize][..3];
    let month = &MONTHS[m as usize - 1][..3];
    let s = ms / 1000 % 86_400;
    let (h, min, s) = (s / 3600, s / 60 % 60, s % 60);
    format!(
        "{weekday} {month} {d:02} {y:04} {h:02}:{min:02}:{s:02} GMT+0000 (Coordinated Universal Time)"
    )
}

fn capital(s: &str) -> String {
    let mut chars = s.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}
fn repeat(min: u64, max: u64, separator: &str, f: impl Fn() -> String) -> String {
    (0..number(min, max))
        .map(|_| f())
        .collect::<Vec<_>>()
        .join(separator)
}
fn sentence() -> String {
    capital(&repeat(3, 10, " ", || pick(LOREM))) + "."
}
fn sentences(min: u64, max: u64) -> String {
    repeat(min, max, " ", sentence)
}
fn full_name() -> String {
    format!("{} {}", at(FIRST), at(LAST))
}
fn user_name() -> String {
    match number(0, 2) {
        0 => format!("{}{}", at(FIRST), number(0, 99)),
        1 => format!("{}.{}", at(FIRST), at(LAST)),
        _ => format!("{}_{}{}", at(FIRST), at(LAST), number(0, 99)),
    }
}
fn domain() -> String {
    format!("{}.{}", at(DOMAIN_WORDS), at(SUFFIXES))
}
fn phone() -> String {
    format!(
        "{}-{}-{}",
        number(200, 999),
        number(200, 999),
        text(DIGITS, 4)
    )
}
fn word() -> String {
    match number(0, 3) {
        0 => pick(PRODUCTS),
        1 => pick(HACKER_NOUNS),
        2 => pick(MATERIALS),
        _ => pick(BS_NOUNS),
    }
}
fn file_stem() -> String {
    repeat(1, 3, "_", || pick(LOREM))
}
fn file_name(files: &[(&str, &str, &str)]) -> String {
    format!("{}.{}", file_stem(), at(files).2)
}
fn image(kind: &str) -> String {
    match kind {
        "" => "http://placeimg.com/640/480".into(),
        _ => format!("http://placeimg.com/640/480/{kind}"),
    }
}
fn coordinate(limit: u64) -> String {
    let value = number(0, limit * 20_000) as f64 / 10_000.0 - limit as f64;
    format!("{value:.4}")
}
fn iban() -> String {
    // Germany: 18 digits, with the check digits of ISO 13616 ("DE00" is 131400).
    let account = text("123456789", 1) + &text(DIGITS, 17);
    let rest = format!("{account}131400")
        .bytes()
        .fold(0u64, |r, b| (r * 10 + u64::from(b - b'0')) % 97);
    format!("DE{:02}{account}", 98 - rest)
}

macro_rules! names {
    ($($name:literal => $value:expr,)*) => {
        /// Every name, with the `$`.
        pub const NAMES: &[&str] = &[$($name),*];

        /// A new value of the variable; the name has the `$` but not the braces.
        pub fn value(name: &str) -> Option<String> {
            Some(match name {
                $($name => $value,)*
                _ => return None,
            })
        }
    };
}

names! {
    "$guid" => uuid(),
    "$timestamp" => (now() / 1000).to_string(),
    "$isoTimestamp" => iso(now()),
    "$randomUUID" => uuid(),
    "$randomInt" => number(0, 1000).to_string(),
    "$randomAlphaNumeric" => text("0123456789abcdefghijklmnopqrstuvwxyz", 1),
    "$randomBoolean" => (number(0, 1) == 1).to_string(),
    "$randomColor" => pick(COLORS),
    "$randomHexColor" => format!("#{}", text(HEX, 6)),
    "$randomAbbreviation" => pick(ABBREVIATIONS),
    "$randomIP" => [1, 0, 0, 1].map(|min| number(min, 254).to_string()).join("."),
    "$randomIPV6" => repeat(8, 8, ":", || text(HEX, 4)),
    "$randomMACAddress" => repeat(6, 6, ":", || text(HEX, 2)),
    "$randomPassword" => text("0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_abcdefghijklmnopqrstuvwxyz", 15),
    "$randomLocale" => pick(LOCALES),
    "$randomUserAgent" => pick(AGENTS),
    "$randomProtocol" => pick(&["http", "https"]),
    "$randomSemver" => [0; 3].map(|_| number(0, 9).to_string()).join("."),
    "$randomFirstName" => pick(FIRST),
    "$randomLastName" => pick(LAST),
    "$randomFullName" => full_name(),
    "$randomNamePrefix" => pick(NAME_PREFIXES),
    "$randomNameSuffix" => pick(NAME_SUFFIXES),
    "$randomJobArea" => pick(JOB_AREAS),
    "$randomJobDescriptor" => pick(JOB_DESCRIPTORS),
    "$randomJobTitle" => format!("{} {} {}", at(JOB_DESCRIPTORS), at(JOB_AREAS), at(JOB_TYPES)),
    "$randomJobType" => pick(JOB_TYPES),
    "$randomPhoneNumber" => phone(),
    "$randomPhoneNumberExt" => format!("{}-{}", number(1, 99), phone()),
    "$randomCity" => pick(CITIES),
    "$randomStreetName" => format!("{} {}", at(STREETS), at(STREET_KINDS)),
    "$randomStreetAddress" => format!("{} {} {}", number(1, 99_999), at(STREETS), at(STREET_KINDS)),
    "$randomCountry" => at(COUNTRIES).0.to_owned(),
    "$randomCountryCode" => at(COUNTRIES).1.to_owned(),
    "$randomLatitude" => coordinate(90),
    "$randomLongitude" => coordinate(180),
    "$randomAvatarImage" => format!("https://avatars.githubusercontent.com/u/{}", number(1, 100_000_000)),
    "$randomImageUrl" => image(""),
    "$randomAbstractImage" => image("abstract"),
    "$randomAnimalsImage" => image("animals"),
    "$randomBusinessImage" => image("business"),
    "$randomCatsImage" => image("cats"),
    "$randomCityImage" => image("city"),
    "$randomFoodImage" => image("food"),
    "$randomNightlifeImage" => image("nightlife"),
    "$randomFashionImage" => image("fashion"),
    "$randomPeopleImage" => image("people"),
    "$randomNatureImage" => image("nature"),
    "$randomSportsImage" => image("sports"),
    "$randomTransportImage" => image("transport"),
    "$randomImageDataUri" => format!(
        "data:image/svg+xml;charset=UTF-8,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20width%3D%22640%22%20height%3D%22480%22%3E%3Crect%20width%3D%22100%25%22%20height%3D%22100%25%22%20fill%3D%22{}%22%2F%3E%3C%2Fsvg%3E",
        at(COLORS)
    ),
    "$randomBankAccount" => text(DIGITS, 8),
    "$randomBankAccountName" => format!("{} Account", at(ACCOUNTS)),
    "$randomCreditCardMask" => text(DIGITS, 4),
    "$randomBankAccountBic" => text(UPPER, 4) + at(COUNTRIES).1 + &text(UPPER, 2) + "1",
    "$randomBankAccountIban" => iban(),
    "$randomTransactionType" => pick(TRANSACTIONS),
    "$randomCurrencyCode" => at(CURRENCIES).0.to_owned(),
    "$randomCurrencyName" => at(CURRENCIES).1.to_owned(),
    "$randomCurrencySymbol" => at(CURRENCIES).2.to_owned(),
    "$randomBitcoin" => pick(&["1", "3"]) + &text("123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz", 33),
    "$randomCompanyName" => match number(0, 2) {
        0 => format!("{} {}", at(LAST), at(COMPANY_SUFFIXES)),
        1 => format!("{} - {}", at(LAST), at(LAST)),
        _ => format!("{}, {} and {}", at(LAST), at(LAST), at(LAST)),
    },
    "$randomCompanySuffix" => pick(COMPANY_SUFFIXES),
    "$randomBs" => format!("{} {} {}", at(BS_VERBS), at(BS_ADJECTIVES), at(BS_NOUNS)),
    "$randomBsAdjective" => pick(BS_ADJECTIVES),
    "$randomBsBuzz" => pick(BS_VERBS),
    "$randomBsNoun" => pick(BS_NOUNS),
    "$randomCatchPhrase" => format!("{} {} {}", at(CATCH_ADJECTIVES), at(CATCH_DESCRIPTORS), at(CATCH_NOUNS)),
    "$randomCatchPhraseAdjective" => pick(CATCH_ADJECTIVES),
    "$randomCatchPhraseDescriptor" => pick(CATCH_DESCRIPTORS),
    "$randomCatchPhraseNoun" => pick(CATCH_NOUNS),
    "$randomDatabaseColumn" => pick(COLUMNS),
    "$randomDatabaseType" => pick(COLUMN_TYPES),
    "$randomDatabaseCollation" => pick(COLLATIONS),
    "$randomDatabaseEngine" => pick(ENGINES),
    "$randomDateFuture" => date(now() + number(1_000, 31_536_000_000)),
    "$randomDatePast" => date(now().saturating_sub(number(1_000, 31_536_000_000))),
    "$randomDateRecent" => date(now().saturating_sub(number(1_000, 86_400_000))),
    "$randomMonth" => pick(MONTHS),
    "$randomWeekday" => pick(WEEKDAYS),
    "$randomDomainName" => domain(),
    "$randomDomainSuffix" => pick(SUFFIXES),
    "$randomDomainWord" => pick(DOMAIN_WORDS),
    "$randomEmail" => format!("{}@{}", user_name(), at(PROVIDERS)),
    "$randomExampleEmail" => format!("{}@example.{}", user_name(), at(&["com", "net", "org"])),
    "$randomUserName" => user_name(),
    "$randomUrl" => format!("{}://{}", at(&["http", "https"]), domain()),
    "$randomFileName" => file_name(FILES),
    "$randomFileType" => at(FILES).0.to_owned(),
    "$randomFileExt" => at(FILES).2.to_owned(),
    "$randomCommonFileName" => file_name(&FILES[..COMMON_FILES]),
    "$randomCommonFileType" => at(&FILES[..COMMON_FILES]).0.to_owned(),
    "$randomCommonFileExt" => at(&FILES[..COMMON_FILES]).2.to_owned(),
    "$randomFilePath" => format!("{}/{}", at(DIRECTORIES), file_name(FILES)),
    "$randomDirectoryPath" => pick(DIRECTORIES),
    "$randomMimeType" => at(FILES).1.to_owned(),
    "$randomPrice" => format!("{}.{}", number(0, 999), text(DIGITS, 2)),
    "$randomProduct" => pick(PRODUCTS),
    "$randomProductAdjective" => pick(PRODUCT_ADJECTIVES),
    "$randomProductMaterial" => pick(MATERIALS),
    "$randomProductName" => format!("{} {} {}", at(PRODUCT_ADJECTIVES), at(MATERIALS), at(PRODUCTS)),
    "$randomDepartment" => pick(DEPARTMENTS),
    "$randomNoun" => pick(HACKER_NOUNS),
    "$randomVerb" => pick(HACKER_VERBS),
    "$randomIngverb" => pick(HACKER_INGVERBS),
    "$randomAdjective" => pick(HACKER_ADJECTIVES),
    "$randomWord" => word(),
    "$randomWords" => repeat(2, 5, " ", word),
    "$randomPhrase" => format!(
        "We need to {} the {} {} {}!",
        at(HACKER_VERBS), at(HACKER_ADJECTIVES), at(ABBREVIATIONS), at(HACKER_NOUNS)
    ),
    "$randomLoremWord" => pick(LOREM),
    "$randomLoremWords" => repeat(3, 3, " ", || pick(LOREM)),
    "$randomLoremSentence" => sentence(),
    "$randomLoremSentences" => sentences(2, 6),
    "$randomLoremParagraph" => sentences(3, 6),
    "$randomLoremParagraphs" => repeat(3, 3, "\n \r", || sentences(3, 6)),
    "$randomLoremText" => repeat(1, 3, "\n", || sentences(2, 5)),
    "$randomLoremSlug" => repeat(3, 3, "-", || pick(LOREM)),
    "$randomLoremLines" => repeat(1, 5, "\n", sentence),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_has_a_value() {
        let mut names = NAMES.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), NAMES.len());
        for name in NAMES {
            for _ in 0..50 {
                assert!(!value(name).unwrap().is_empty(), "{name}");
            }
        }
        assert_eq!(value("$nope"), None);
        assert_eq!(value("guid"), None);
    }

    #[test]
    fn values_have_the_right_form() {
        let is = |name: &str, form: &str| {
            let form = regex::Regex::new(&format!("^(?:{form})$")).unwrap();
            for _ in 0..200 {
                let v = value(name).unwrap();
                assert!(form.is_match(&v), "{name}: {v}");
            }
        };
        is(
            "$guid",
            "[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}",
        );
        is("$timestamp", r"\d{10}");
        is("$isoTimestamp", r"20\d\d-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z");
        is("$randomInt", r"\d{1,3}|1000");
        is("$randomEmail", r"[A-Za-z0-9._]+@[a-z]+\.com");
        is("$randomIPV6", "([0-9a-f]{4}:){7}[0-9a-f]{4}");
        is("$randomMACAddress", "([0-9a-f]{2}:){5}[0-9a-f]{2}");
        is("$randomPassword", r"\w{15}");
        is("$randomPrice", r"\d{1,3}\.\d\d");
        is("$randomPhoneNumber", r"\d{3}-\d{3}-\d{4}");
        is("$randomLatitude", r"-?\d{1,2}\.\d{4}");
        is(
            "$randomDatePast",
            r"(Mon|Tue|Wed|Thu|Fri|Sat|Sun) [A-Z][a-z]{2} \d\d \d{4} \d\d:\d\d:\d\d GMT\+0000 \(.*\)",
        );
    }

    #[test]
    fn dates_follow_the_calendar() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(951_782_400_123), "2000-02-29T00:00:00.123Z");
        assert_eq!(iso(1_798_156_799_000), "2026-12-24T23:59:59.000Z");
        assert!(date(1_798_156_799_000).starts_with("Thu Dec 24 2026 23:59:59 GMT+0000"));
    }

    #[test]
    fn ibans_have_valid_check_digits() {
        for _ in 0..100 {
            let v = iban();
            let digits = format!("{}1314{}", &v[4..], &v[2..4]);
            let rest = digits
                .bytes()
                .fold(0u64, |r, b| (r * 10 + u64::from(b - b'0')) % 97);
            assert_eq!((v.len(), rest), (22, 1), "{v}");
        }
    }
}
