use crate::panel::pictures;
use bc_proto::Feature;

pub struct About {
    pub name: &'static str,
    pub icon: &'static str,
    /// Empty without one.
    pub key: &'static str,
    pub text: &'static str,
}

pub const fn about(feature: Feature) -> About {
    match feature {
        Feature::Pictures => About {
            name: pictures::ABOUT.name,
            icon: pictures::ABOUT.icon,
            key: pictures::ABOUT.key,
            text: "A list of every picture in a thread. Without it, pictures still show in the conversation and open large.",
        },
        Feature::Phone => About {
            name: "Phone",
            icon: "bc/phone.svg",
            key: "Ctrl+Shift+P",
            text: "Threads on your phone, over Tailscale, and notifications. Turning it off ends both and keeps the paired phones.",
        },
        Feature::BrowserTabs => About {
            name: "Chrome tabs",
            icon: "bc/browser-tabs.svg",
            key: "Ctrl+Shift+I",
            text: "Pages that are open in Chrome as part of a message. Turning it off ends the connection to Chrome and keeps the saved pages.",
        },
        Feature::HidePrivateTabs => About {
            name: "Hide private tabs",
            icon: "icons/eye-off.svg",
            key: "",
            text: "The list of Chrome tabs leaves out those of private and guest windows.",
        },
    }
}
