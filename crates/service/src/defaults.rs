//! Game launchers that write a lot on purpose. Signer names as read from the real programs.
use wearwarden_core::{index::Exclusions, sample::AppKey};

const LAUNCHERS: &[(&str, &[&str])] = &[
    ("Epic Games Inc.", &["epicgameslauncher.exe"]),
    (
        "Valve Corp.",
        &["steam.exe", "steamwebhelper.exe", "steamservice.exe"],
    ),
    ("UBISOFT ENTERTAINMENT INC.", &["ubisoftconnect.exe", "upc.exe"]),
    // Two spaces, exactly as GOG's certificate has it.
    ("GOG  sp. z o.o", &["galaxyclient.exe", "galaxyclientservice.exe"]),
    (
        "Electronic Arts, Inc.",
        &["eadesktop.exe", "eabackgroundservice.exe", "eacefsubprocess.exe"],
    ),
    ("Blizzard Entertainment, Inc.", &["battle.net.exe", "agent.exe"]),
];

pub fn exclusions() -> Exclusions {
    Exclusions(
        LAUNCHERS
            .iter()
            .flat_map(|(publisher, programs)| {
                programs.iter().map(move |program| AppKey {
                    publisher: Some((*publisher).to_string()),
                    program: (*program).to_string(),
                })
            })
            .collect(),
    )
}
