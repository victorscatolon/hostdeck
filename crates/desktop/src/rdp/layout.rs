//! Keyboard layout of this computer. RDP sends positions of keys, so the server has to use the same
//! layout. Zero leaves the choice to the server.

#[cfg(windows)]
pub fn current() -> u32 {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let layouts = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Keyboard Layout");
    let read = |key: &str, value: &str| -> Option<String> {
        let key = layouts.as_ref().ok()?.open_subkey(key).ok()?;
        key.get_value(value).ok()
    };
    // The first one is the default. A variation, such as ABNT2, is a substitute of the language.
    let first = read("Preload", "1").unwrap_or_default();
    let layout = read("Substitutes", &first).unwrap_or(first);
    from_registry(&layout)
}

#[cfg(any(windows, test))]
fn from_registry(layout: &str) -> u32 {
    match u32::from_str_radix(layout, 16) {
        // The two Brazilian layouts are the same file, and xrdp only knows the first number.
        Ok(0x0001_0416) => 0x0416,
        Ok(layout) => layout,
        Err(_) => 0,
    }
}

#[cfg(target_os = "linux")]
pub fn current() -> u32 {
    let config = std::fs::read_to_string("/etc/default/keyboard").unwrap_or_default();
    from_xkb(&config)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn current() -> u32 {
    0
}

/// The first layout of a Debian keyboard file; the desktop may be using another one.
#[cfg(any(target_os = "linux", test))]
fn from_xkb(config: &str) -> u32 {
    let value = |name: &str| {
        config
            .lines()
            .find_map(|l| l.trim().strip_prefix(name)?.strip_prefix('='))
            .unwrap_or_default()
            .trim_matches('"')
            .split(',')
            .next()
            .unwrap_or_default()
    };
    match (value("XKBLAYOUT"), value("XKBVARIANT")) {
        ("br", _) => 0x0416,
        ("us", "intl" | "altgr-intl") => 0x0002_0409,
        ("us", _) => 0x0409,
        ("gb", _) => 0x0809,
        ("pt", _) => 0x0816,
        ("es", _) => 0x040A,
        ("latam", _) => 0x080A,
        ("fr", _) => 0x040C,
        ("be", _) => 0x080C,
        ("ch", "fr") => 0x100C,
        ("ch", _) => 0x0807,
        ("de" | "at", _) => 0x0407,
        ("it", _) => 0x0410,
        ("nl", _) => 0x0413,
        ("dk", _) => 0x0406,
        ("se", _) => 0x041D,
        ("no", _) => 0x0414,
        ("fi", _) => 0x040B,
        ("pl", _) => 0x0415,
        ("jp", _) => 0x0411,
        ("ru", _) => 0x0419,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_layouts_of_windows() {
        assert_eq!(from_registry("00010416"), 0x0416);
        assert_eq!(from_registry("00020409"), 0x0002_0409);
        assert_eq!(from_registry(""), 0);
    }

    #[test]
    fn reads_the_keyboard_file_of_debian() {
        let file = "# KEYBOARD\nXKBMODEL=\"abnt2\"\nXKBLAYOUT=\"br,us\"\nXKBVARIANT=\",intl\"\n";
        assert_eq!(from_xkb(file), 0x0416);
        assert_eq!(
            from_xkb("XKBLAYOUT=\"us\"\nXKBVARIANT=\"intl\""),
            0x0002_0409
        );
        assert_eq!(from_xkb("XKBLAYOUT=us"), 0x0409);
        assert_eq!(from_xkb(""), 0);
    }
}
