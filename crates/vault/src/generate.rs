use hostdeck_core::model::PasswordOptions;
use hostdeck_core::{Error, Result, Secret};
use zeroize::Zeroizing;

const AMBIGUOUS: &str = "Il1|O0o";
const MIN: u32 = 4;
const MAX: u32 = 256;

/// Random password with at least one character of each chosen type.
pub fn generate_password(options: &PasswordOptions) -> Result<Secret> {
    let sets: Vec<Vec<char>> = [
        (options.lowercase, "abcdefghijklmnopqrstuvwxyz"),
        (options.uppercase, "ABCDEFGHIJKLMNOPQRSTUVWXYZ"),
        (options.digits, "0123456789"),
        (options.symbols, "!#$%&*+-.:;=?@^_~|"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, set)| {
        set.chars()
            .filter(|c| !options.avoid_ambiguous || !AMBIGUOUS.contains(*c))
            .collect()
    })
    .collect();
    if sets.is_empty() || !(MIN..=MAX).contains(&options.length) {
        return Err(Error::invalid("invalid password options"));
    }
    let all: Vec<char> = sets.iter().flatten().copied().collect();
    // Drawing again until every type shows up keeps all the valid passwords equally likely.
    loop {
        let mut out = Zeroizing::new(String::with_capacity(options.length as usize));
        for _ in 0..options.length {
            out.push(all[below(all.len())?]);
        }
        if sets.iter().all(|set| out.chars().any(|c| set.contains(&c))) {
            return Ok(Secret::new(std::mem::take(&mut *out)));
        }
    }
}

/// Uniform index, discarding the bytes that would favour the first ones. `n` is at most 256.
fn below(n: usize) -> Result<usize> {
    let limit = 256 - 256 % n;
    loop {
        let [byte] = crate::key::random::<1>()?;
        if usize::from(byte) < limit {
            return Ok(usize::from(byte) % n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: PasswordOptions = PasswordOptions {
        length: 4,
        lowercase: true,
        uppercase: true,
        digits: true,
        symbols: true,
        avoid_ambiguous: true,
    };

    #[test]
    fn respects_the_options() {
        for _ in 0..200 {
            let p = generate_password(&ALL).unwrap();
            let p = p.expose();
            assert_eq!(p.len(), 4);
            assert!(p.chars().any(|c| c.is_ascii_lowercase()));
            assert!(p.chars().any(|c| c.is_ascii_uppercase()));
            assert!(p.chars().any(|c| c.is_ascii_digit()));
            assert!(p.chars().any(|c| c.is_ascii_punctuation()));
            assert!(!p.contains(|c| AMBIGUOUS.contains(c)));
        }
        let digits = PasswordOptions {
            length: 256,
            lowercase: false,
            uppercase: false,
            symbols: false,
            ..ALL
        };
        let p = generate_password(&digits).unwrap();
        assert!(p.expose().len() == 256 && p.expose().chars().all(|c| c.is_ascii_digit()));
        assert!(
            generate_password(&PasswordOptions {
                digits: false,
                ..digits
            })
            .is_err()
        );
        assert!(generate_password(&PasswordOptions { length: 3, ..ALL }).is_err());
    }
}
