use super::*;
use bc_proto::{AccountId, ProjectId, Prompt, ThreadId};

#[test]
fn draft_and_delivery_transitions() {
    let config = Config {
        mode: None,
        account: AccountId(1),
        model: None,
        effort: None,
        teleport: None,
        ultracode: false,
    };
    for place in [Place::Thread(ThreadId(1)), Place::NewIn(ProjectId(2))] {
        let mut d = Draft::default();
        assert!(!d.can_save());
        d.edit(Rope::from("new"));
        assert!(!d.loaded);
        assert!(!d.can_save());
        d.loaded = true;
        for text in ["", " ", "\n", "\t"] {
            d.edit(Rope::from(text));
            assert!(d.can_save());
            assert!(
                d.begin(place, config.clone(), false, None, AgentView::Native)
                    .is_none()
            );
        }
        let mut previous = None;
        for text in ["Hello", " Olá\n", "Hello"] {
            d.edit(Rope::from(text));
            assert!(d.can_save());
            let call = d
                .begin(place, config.clone(), false, None, AgentView::Native)
                .unwrap();
            let request = d.sending().unwrap();
            assert_ne!(previous, Some(request));
            previous = Some(request);
            assert!(!d.can_save());
            assert_eq!(
                call,
                match place {
                    Place::Thread(thread) => Call::Send {
                        by: None,
                        thread,
                        request,
                        account: config.account,
                        was: Prompt::default(),
                        prompt: text.into()
                    },
                    Place::NewIn(project) => Call::Start {
                        project,
                        request,
                        config: config.clone(),
                        was: Prompt::default(),
                        prompt: text.into(),
                        worktree: false,
                        approach: None,
                    },
                }
            );
            assert!(
                d.begin(place, config.clone(), false, None, AgentView::Native)
                    .is_none()
            );
            d.delivery = Delivery::Refused(request);
            assert!(d.can_save());
            d.delivery = Delivery::Unanswered(request);
            d.edit(Rope::from(text));
            assert!(!d.can_save());
            assert_eq!(
                d.begin(place, config.clone(), false, None, AgentView::Native)
                    .unwrap(),
                call
            );
            d.delivery = Delivery::Refused(request);
        }
    }
}

#[test]
fn text_bound_is_in_bytes() {
    for (n, allowed) in [(MAX_TEXT / 2, true), (MAX_TEXT / 2 + 1, false)] {
        let mut d = Draft::default();
        d.edit(Rope::from("ø".repeat(n).as_str()));
        let config = Config {
            mode: None,
            account: AccountId(1),
            model: None,
            effort: None,
            teleport: None,
            ultracode: false,
        };
        assert_eq!(
            d.begin(
                Place::Thread(ThreadId(1)),
                config,
                false,
                None,
                AgentView::Native
            )
            .is_some(),
            allowed
        );
    }
}
