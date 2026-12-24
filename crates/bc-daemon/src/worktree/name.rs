/// The longest name of a branch, without the number behind it.
const MOST: usize = 40;

/// What a branch and its folder can be called, best first: after the title, and then with a number.
pub fn names(title: &str) -> impl Iterator<Item = String> {
    let name = name(title);
    (1u64..).map(move |n| match n {
        1 => name.clone(),
        n => format!("{name}-{n}"),
    })
}

fn name(title: &str) -> String {
    let mut plain = String::new();
    title
        .chars()
        .flat_map(char::to_lowercase)
        .for_each(|c| letter(c, &mut plain));
    let mut name = String::new();
    // Git takes 40 hexadecimal digits for a commit, whatever branch has that name.
    let words = plain.split(' ').filter(|w| (1..MOST).contains(&w.len()));
    for word in words {
        if !name.is_empty() {
            if name.len() + 1 + word.len() > MOST {
                break;
            }
            name.push('-');
        }
        name.push_str(word);
    }
    if name.is_empty() {
        name.push_str("thread");
    }
    name
}

/// A letter without its marks, in ASCII. What has no such letter ends a word.
fn letter(c: char, to: &mut String) {
    to.push_str(match c {
        'a'..='z' | '0'..='9' => return to.push(c),
        // Marks that are characters of their own, after their letter.
        '\u{300}'..='\u{36f}' => "",
        'à'..='å' | 'ā' | 'ă' | 'ą' | 'ª' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'º' => "o",
        'œ' => "oe",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' => "t",
        'þ' => "th",
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        _ => " ",
    });
}

#[test]
fn a_branch_is_called_after_the_title() {
    let long = "a".repeat(39);
    for (title, expected) in [
        ("arruma o login do portal", "arruma-o-login-do-portal"),
        (
            "Correção da paginação: não é só isso!",
            "correcao-da-paginacao-nao-e-so-isso",
        ),
        ("ÀÉÎÕÜ Ç Ñ 1º 2ª", "aeiou-c-n-1o-2a"),
        // The marks as characters of their own, as macOS writes them.
        ("Correc\u{327}a\u{303}o", "correcao"),
        ("Straße Łódź İstanbul", "strasse-lodz-istanbul"),
        ("🍪 cookie 🍪🍪 jar", "cookie-jar"),
        ("🍪", "thread"),
        ("!!! ??? ...", "thread"),
        ("", "thread"),
        ("исправить", "thread"),
        ("исправить login", "login"),
        ("HEAD", "head"),
        ("-x", "x"),
        ("--force", "force"),
        ("a.lock", "a-lock"),
        ("..", "thread"),
        ("a..b@{1}~^:?*[\\", "a-b-1"),
        ("/etc/../passwd", "etc-passwd"),
        ("two\nlines\tand\u{a0}more", "two-lines-and-more"),
        // 40 characters fit, and a word that does not is left out whole.
        (
            "1234567890 1234567890 1234567890 1234567 more",
            "1234567890-1234567890-1234567890-1234567",
        ),
        (
            "1234567890 1234567890 1234567890 12345678 x",
            "1234567890-1234567890-1234567890",
        ),
        (&long, &long),
        (&"a".repeat(40), "thread"),
        (&format!("{} is wrong", "f".repeat(64)), "is-wrong"),
        (&"ação ".repeat(100_000), &["acao"; 8].join("-")),
    ] {
        let name = name(title);
        assert_eq!(name, expected, "{title:.80}");
        assert!(name.len() <= MOST);
    }
    let first: Vec<_> = names("Ação").take(3).collect();
    assert_eq!(first, ["acao", "acao-2", "acao-3"]);
}
