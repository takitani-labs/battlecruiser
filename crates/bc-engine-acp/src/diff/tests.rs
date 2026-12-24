use super::*;

#[test]
fn hunks_have_three_lines_around_a_change() {
    let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14\n15\n16\n17\n18\n";
    let new = "1\n2\n3\n4\nfive\n6\n7\n8\n9\n10\n11\n12\n13\n14\n15\n16\n17\n17b\n18\n";
    let (changed, text) = unified(old, new);
    assert_eq!((changed.added, changed.removed), (2, 1));
    assert_eq!(
        text,
        "@@ -2,7 +2,7 @@\n 2\n 3\n 4\n-5\n+five\n 6\n 7\n 8\n@@ -15,4 +15,5 @@\n 15\n 16\n 17\n+17b\n 18\n"
    );
}

#[test]
fn an_empty_side_names_the_line_before_it() {
    assert_eq!(unified("", "a\nb").1, "@@ -0,0 +1,2 @@\n+a\n+b\n");
    assert_eq!(unified("a", "").1, "@@ -1,1 +0,0 @@\n-a\n");
    assert_eq!(unified("a\r\nb\n", "a\nb").1, "");
    assert_eq!(unified("", "").1, "");
}

/// Every pair of short texts, against the longest common part found the slow way.
#[test]
fn every_diff_is_the_shortest_and_leads_to_the_new_text() {
    let texts: Vec<Vec<&str>> = (0..=6)
        .flat_map(|n| (0..1 << n).map(move |bits| (n, bits)))
        .map(|(n, bits)| {
            (0..n)
                .map(|i| if bits >> i & 1 == 1 { "a" } else { "b" })
                .collect()
        })
        .collect();
    for old in &texts {
        for new in &texts {
            let sides = compare(old, new);
            let (mut from, mut to) = (0, 0);
            for side in &sides {
                if *side == Side::Both {
                    assert_eq!(old[from], new[to]);
                }
                from += usize::from(*side != Side::New);
                to += usize::from(*side != Side::Old);
            }
            assert_eq!((from, to), (old.len(), new.len()));
            let both = sides.iter().filter(|s| **s == Side::Both).count();
            assert_eq!(both, common(old, new), "{old:?} {new:?}");
        }
    }
}

fn common(old: &[&str], new: &[&str]) -> usize {
    let mut row = vec![0; new.len() + 1];
    for a in old {
        let mut corner = 0;
        for (i, b) in new.iter().enumerate() {
            let above = row[i + 1];
            row[i + 1] = if a == b {
                corner + 1
            } else {
                above.max(row[i])
            };
            corner = above;
        }
    }
    row[new.len()]
}

#[test]
fn texts_that_have_nothing_in_common_are_one_change() {
    let old: String = (0..50_000).map(|i| format!("old {i}\n")).collect();
    let new: String = (0..50_000).map(|i| format!("new {i}\n")).collect();
    let (changed, text) = unified(&old, &new);
    assert_eq!((changed.added, changed.removed), (50_000, 50_000));
    assert_eq!(text.matches("@@ -").count(), 1);
}
