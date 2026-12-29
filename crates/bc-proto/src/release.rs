use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    pub const OURS: Self = {
        const fn number(s: &str) -> u32 {
            match u32::from_str_radix(s, 10) {
                Ok(n) => n,
                Err(_) => panic!("The package version must fit in three u32s"),
            }
        }
        Self(
            number(env!("CARGO_PKG_VERSION_MAJOR")),
            number(env!("CARGO_PKG_VERSION_MINOR")),
            number(env!("CARGO_PKG_VERSION_PATCH")),
        )
    };
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

impl FromStr for Version {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        let mut parts = s.split('.');
        let mut next = || {
            let part = parts.next().ok_or(())?;
            if part.starts_with('+') || (part.starts_with('0') && part.len() > 1) {
                return Err(());
            }
            part.parse().map_err(|_| ())
        };
        let version = Self(next()?, next()?, next()?);
        parts.next().is_none().then_some(version).ok_or(())
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub notes: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_three_plain_numbers_in_numeric_order() {
        assert_eq!(Version::OURS.to_string(), env!("CARGO_PKG_VERSION"));
        let mut last = None;
        for s in [
            "0.0.0",
            "0.2.9",
            "0.2.10",
            "0.10.0",
            "1.0.0",
            "4294967295.0.0",
        ] {
            let v: Version = s.parse().unwrap();
            assert_eq!(v.to_string(), s);
            assert!(Some(v) > last);
            last = Some(v);
        }
        for s in [
            "",
            "1",
            "1.2",
            "1.2.",
            "1..3",
            "1.2.3.4",
            "v1.2.3",
            "+1.2.3",
            "1.-2.3",
            "1.2.+3",
            "01.2.3",
            "1.02.3",
            "1.2.03",
            "1.2.3-alpha",
            "1.2.3+build",
            " 1.2.3",
            "1.2.3\n",
            "1.2.4294967296",
        ] {
            assert!(s.parse::<Version>().is_err(), "{s:?}");
        }
    }
}
