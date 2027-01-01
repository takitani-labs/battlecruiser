use super::*;
use bc_proto::{Approach, Feature, Lineup, Skill, SkillSetup, SlashCommand};

fn skill(always: bool) -> SkillSetup {
    let mut setup = Skill::Yamato.usual();
    setup.lineups.push(Lineup {
        id: 2,
        name: "Night shift".into(),
        ..setup.lineups[0].clone()
    });
    SkillSetup {
        on: true,
        always,
        ..setup
    }
}

fn with(always: bool) -> Shell {
    Shell {
        skills: vec![skill(always)],
        ..shell()
    }
}

const NIGHT: Approach = Approach::With(Skill::Yamato, 2);

impl Ui<'_> {
    /// Whether the button says that the thread has a skill. `None` when there is no button.
    fn skill(&mut self) -> Option<bool> {
        self.cx.run_until_parked();
        let is = |cx: &mut VisualTestContext, name| cx.debug_bounds(name).is_some();
        match (is(self.cx, "skill on"), is(self.cx, "skill off")) {
            (false, false) => None,
            (on, _) => Some(on),
        }
    }

    fn works_with(&mut self, approach: Approach) {
        self.update(|pane, _, cx| pane.work_with(approach, cx));
    }

    fn starts_with(&self) -> (u64, Option<Approach>) {
        loop {
            if let (id, Call::Start { approach, .. }) = self.next() {
                return (id, approach);
            }
        }
    }
}

#[gpui::test]
fn the_button_is_there_only_while_a_skill_is_on(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(NEW);
    ui.draft("");
    assert_eq!(ui.skill(), None);
    ui.push(ServerMsg::Skills(vec![Skill::Yamato.usual()]));
    assert_eq!(ui.skill(), None);
    ui.push(ServerMsg::Skills(vec![skill(false)]));
    assert_eq!(ui.skill(), Some(false));
    ui.push(ServerMsg::Skills(vec![skill(true)]));
    assert_eq!(ui.skill(), Some(true));
    ui.push(ServerMsg::Off([Feature::Agents].into()));
    assert_eq!(ui.skill(), None);
}

#[gpui::test]
fn a_new_thread_takes_what_its_person_chose_and_else_leaves_it_to_the_daemon(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::new(cx, with(true));
    ui.show(NEW);
    ui.draft("fix it");
    ui.keys("enter");
    let (id, approach) = ui.starts_with();
    assert_eq!(approach, None);
    ui.error(id, ErrorCode::Internal);
    ui.works_with(Approach::Alone);
    assert_eq!(ui.skill(), Some(false));
    ui.works_with(NIGHT);
    assert_eq!(ui.skill(), Some(true));
    ui.keys("enter");
    assert_eq!(ui.starts_with().1, Some(NIGHT));
}

#[gpui::test]
fn a_thread_changes_at_once_for_every_window(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, with(false));
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("");
    assert_eq!(ui.skill(), Some(false));
    ui.works_with(NIGHT);
    let id = loop {
        let (id, call) = ui.next();
        if let Call::SetApproach { thread, approach } = call {
            assert_eq!((thread, approach), (ONE, NIGHT));
            break id;
        }
    };
    ui.reply(id, Ok(Reply::Done));
    let mut row = thread(ONE);
    row.approach = NIGHT;
    ui.push(ServerMsg::Thread(row.clone()));
    assert_eq!(ui.skill(), Some(true));
    // Those that an agent opened do one part of the work of another.
    row.opened_by = Some(TWO);
    ui.push(ServerMsg::Thread(row));
    assert_eq!(ui.skill(), None);
}

#[gpui::test]
fn the_slash_menu_has_ours_before_those_of_the_agent(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, with(false));
    ui.show(NEW);
    ui.draft("");
    ui.cx.simulate_input("/yam");
    let id = loop {
        if let (id, Call::Commands { .. }) = crate::store::any_call(&ui.calls) {
            break id;
        }
    };
    let own = |name: &str| SlashCommand {
        name: name.into(),
        description: "Of the agent".into(),
        aliases: vec![],
    };
    let commands = vec![own("/review"), own("/yamato")];
    ui.reply(id, Ok(Reply::Commands(commands)));
    ui.cx.simulate_keystrokes("down tab");
    ui.cx.run_until_parked();
    assert_eq!(ui.text().trim_end(), "/yamato night-shift");
    ui.update(|pane, _, cx| {
        let all = pane.own_commands(cx);
        let all: Vec<_> = all.iter().map(|c| &*c.name).collect();
        assert_eq!(all, ["/yamato", "/yamato night-shift"]);
    });
}
