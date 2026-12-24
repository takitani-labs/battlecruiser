//! Finding a name in a list by typing some of it. Case and accents do not matter.

use std::cmp::Ordering;

/// What to compare. Fold a list once, not at every key press.
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(plain)
        .collect()
}

fn plain(c: char) -> char {
    match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è'..='ë' | 'ē' | 'ę' | 'ě' => 'e',
        'ğ' => 'g',
        'ì'..='ï' | 'ī' | 'ı' => 'i',
        'ł' | 'ľ' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ś' | 'š' | 'ş' => 's',
        'ť' | 'ţ' => 't',
        'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        c => c,
    }
}

/// The indexes of the names that match, best first: the whole name, its start, the start of a word in it, anywhere in
/// it, then its letters in order. Equal ones keep their order, and an empty query keeps every name.
pub fn rank(query: &str, names: &[String]) -> Vec<usize> {
    let query = fold(query);
    let score = |name: &str| {
        if query.is_empty() || name == query {
            Some(0)
        } else if name.starts_with(&query) {
            Some(1)
        } else if name
            .match_indices(&query)
            .any(|(at, _)| !name[..at].ends_with(char::is_alphanumeric))
        {
            Some(2)
        } else if name.contains(&query) {
            Some(3)
        } else {
            let mut rest = name.chars();
            query.chars().all(|c| rest.any(|n| n == c)).then_some(4)
        }
    };
    let names = names.iter().enumerate();
    let mut found: Vec<(u8, usize)> = names
        .filter_map(|(i, name)| Some((score(name)?, i)))
        .collect();
    found.sort_unstable();
    found.into_iter().map(|(_, i)| i).collect()
}

/// Both the words and the text come from `fold`.
pub fn has_words(words: &[&str], text: &str) -> bool {
    words.iter().all(|word| text.contains(*word))
}

/// The order people expect of names with numbers in them: `v2` before `v10`. Both come from `fold`.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a, b);
    loop {
        let (x, y) = (digits(a), digits(b));
        let order = if x.is_empty() || y.is_empty() {
            let (mut p, mut q) = (a.chars(), b.chars());
            let (c, d) = (p.next(), q.next());
            if c.is_none() || c != d {
                return c.cmp(&d);
            }
            (a, b) = (p.as_str(), q.as_str());
            continue;
        } else {
            let (m, n) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
            m.len()
                .cmp(&n.len())
                .then_with(|| m.cmp(n))
                .then_with(|| x.len().cmp(&y.len()))
        };
        if order.is_ne() {
            return order;
        }
        (a, b) = (&a[x.len()..], &b[y.len()..]);
    }
}

fn digits(text: &str) -> &str {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best(query: &str, names: &[&str]) -> Vec<String> {
        let folded: Vec<String> = names.iter().map(|n| fold(n)).collect();
        rank(query, &folded)
            .into_iter()
            .map(|i| names[i].to_string())
            .collect()
    }

    #[test]
    fn the_closest_name_comes_first() {
        let names = [
            "reimporter",
            "my-importer",
            "i-am-porter",
            "importer-web",
            "Importer",
            "exports",
        ];
        let found = [
            "Importer",
            "importer-web",
            "my-importer",
            "reimporter",
            "i-am-porter",
        ];
        assert_eq!(best("importer", &names), found);
        assert_eq!(best("", &names), names);
        assert_eq!(best("zzz", &names), [""; 0]);
    }

    #[test]
    fn case_and_accents_do_not_matter() {
        assert_eq!(
            best("licitacoes", &["Licitações", "Licitac\u{327}o\u{303}es"]).len(),
            2
        );
        assert_eq!(best("AÇÃO", &["acao"]).len(), 1);
        assert!(has_words(
            &["retry", "impor"],
            &fold("Fix the RETRY loop importer client-max")
        ));
        assert!(!has_words(
            &["retry", "orbit"],
            &fold("Fix the retry loop importer")
        ));
    }

    #[test]
    fn numbers_count() {
        let mut names = ["v10", "v2", "v2a", "v02", "a", "v", "v1"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["a", "v", "v1", "v2", "v2a", "v02", "v10"]);
    }
}
