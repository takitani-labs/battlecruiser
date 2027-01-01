//! What an agent reads besides the words of the person when a skill of ours is to do the work.

use crate::db;
use bc_proto::{Approach, Feature, Skill, SkillSetup, ThreadId, slug};
use rusqlite::{Connection, OpenFlags, Result};
use std::path::Path;

/// The message as the agent of this thread gets it, where that is not how the person wrote it.
pub fn told(db: &Connection, thread: ThreadId, text: &str) -> Result<Option<String>> {
    // What begins like this is for the program of the agent, or for the skill.
    let command = text.trim_start().starts_with(['/', '!']);
    let approach = db::approach_of(db, thread)?;
    let mentions = |skill: Skill| {
        let words = text.split(|c: char| !c.is_alphanumeric());
        words
            .into_iter()
            .any(|w| w.eq_ignore_ascii_case(skill.id()))
    };
    if approach.is_alone() && !Skill::ALL.into_iter().any(mentions) {
        return Ok(None);
    }
    if db::off(db)?.contains(&Feature::Agents) || !db::opens(db, thread)? {
        return Ok(None);
    }
    for setup in db::skills(db)?.iter().filter(|setup| setup.on) {
        let skill = setup.skill;
        if let Some((lineup, task)) = setup.asked(text) {
            let task = match task {
                "" => {
                    "The person gave no task with it. Ask what to do, unless the conversation already says it."
                }
                task => task,
            };
            let read = read(setup, &lineup.name);
            return Ok(Some(format!(
                "Do this with {}, a skill of Battlecruiser. {read} and follow what it prints.\n\n{task}",
                skill.name()
            )));
        }
        if command {
            continue;
        }
        let lineup = match approach {
            Approach::With(chosen, id) if chosen == skill => setup.lineup(id),
            _ => None,
        };
        let note = if let Some(lineup) = lineup {
            format!(
                "The person wants the work in this thread done with {}, a skill of Battlecruiser. If this message asks for a change: {} and follow what it prints, unless you already do. Answer questions yourself.",
                skill.name(),
                read(setup, &lineup.name)
            )
        } else if mentions(skill)
            && let Some(lineup) = setup.lineups.first()
        {
            format!(
                "{} is a skill of Battlecruiser. If the person asks for it here: {} and follow what it prints, unless you already do.",
                skill.name(),
                read(setup, &lineup.name)
            )
        } else {
            continue;
        };
        return Ok(Some(format!("{}\n\n({note})", text.trim_end())));
    }
    Ok(None)
}

fn read(setup: &SkillSetup, lineup: &str) -> String {
    format!(
        "Run \"$BATTLECRUISERD\" agents skill {} {}",
        setup.skill.id(),
        slug(lineup)
    )
}

/// The same outside the hub. Without an answer the agent gets what the person wrote.
pub fn told_in(home: &Path, thread: ThreadId, text: &str) -> Option<String> {
    let path = home.join(crate::DATABASE);
    let open = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY);
    open.and_then(|db| told(&db, thread, text))
        .unwrap_or_else(|error| {
            log!("Could not read the skills: {error}");
            None
        })
}
