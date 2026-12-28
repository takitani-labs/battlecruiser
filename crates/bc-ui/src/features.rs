use crate::panel::pictures;
use bc_proto::Feature;

pub struct About {
    pub name: &'static str,
    pub icon: &'static str,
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
            text: "Threads on your phone, over Tailscale. Turning it off closes the way in and keeps the paired phones.",
        },
    }
}
