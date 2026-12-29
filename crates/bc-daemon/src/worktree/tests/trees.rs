use super::*;
use crate::worktree::trees::{around, list};
use bc_proto::Tree;

fn tree(folder: &Path, branch: Option<&str>) -> Tree {
    Tree {
        folder: folder.to_str().unwrap().into(),
        branch: branch.map(Into::into),
        gone: false,
    }
}

#[test]
fn an_agent_is_found_in_a_worktree_that_it_made_itself() {
    let repo = Repo::new();
    repo.write("src/file", "");
    repo.commit("second");
    // Beside the repository, and inside it like those of Claude.
    let (beside, inside) = (repo.around().join("x"), repo.at(".claude/worktrees/y"));
    let add = ["worktree", "add", "--quiet", "-b"];
    for (branch, path) in [("x", &beside), ("y", &inside)] {
        let path = path.to_str().unwrap();
        repo.run("", &[&add[..], &[branch, path]].concat());
    }
    let own = repo.at("src");
    let at = |path: &Path| around(&repo.git, &own, path);
    assert_eq!(
        at(&beside.join("src")),
        Some(Some(tree(&beside, Some("x"))))
    );
    assert_eq!(
        at(&inside.join("src")),
        Some(Some(tree(&inside, Some("y"))))
    );
    assert_eq!(at(&repo.at("")), Some(None));
    // The other way round: a thread with a worktree, whose agent goes to the repository.
    let home = tree(
        &repo.at("").components().collect::<PathBuf>(),
        Some("master"),
    );
    assert_eq!(around(&repo.git, &beside, &own), Some(Some(home)));
    said(&repo.git, &beside, &["switch", "--quiet", "--detach"]);
    assert_eq!(at(&beside), Some(Some(tree(&beside, None))));

    let other = Repo::new();
    assert_eq!(at(&other.at("")), None);
    assert_eq!(at(&repo.around()), None);
    fs::remove_dir_all(&beside).unwrap();
    assert_eq!(at(&beside), None);
}

#[test]
fn every_worktree_is_listed_whoever_made_it() {
    let repo = Repo::new();
    let home = repo.at("").components().collect::<PathBuf>();
    let made = repo.made("fix it").path;
    let (a, z) = (repo.around().join("a"), repo.around().join("z"));
    for path in [&z, &a] {
        let path = path.to_str().unwrap();
        repo.run("", &["worktree", "add", "--quiet", "--detach", path]);
    }
    fs::remove_dir_all(&z).unwrap();
    let gone = Tree {
        gone: true,
        ..tree(&z, None)
    };
    let all = [
        tree(&home, Some("master")),
        tree(&a, None),
        tree(Path::new(&made), Some("fix-it")),
        gone,
    ];
    for folder in [&home, &a] {
        assert_eq!(list(&repo.git, folder).unwrap().unwrap(), all);
    }
    assert_eq!(list(&repo.git, &repo.around()), Ok(None));
    assert!(list(&repo.git, &z).unwrap_err().contains("is gone"));
}
