//! Opens a link in the browser and profile a person picks, since each can be signed in to a different account.

use std::{
    io::{self, IsTerminal, Write},
    path::Path,
    process::{Command, Stdio},
};

use serde_json::Value;

/// Mac browsers with profiles, and where each keeps the list.
const WITH_PROFILES: [(&str, &str); 5] = [
    ("Google Chrome", "Google/Chrome"),
    ("Microsoft Edge", "Microsoft Edge"),
    ("Brave Browser", "BraveSoftware/Brave-Browser"),
    ("Vivaldi", "Vivaldi"),
    ("Chromium", "Chromium"),
];
const OTHERS: [&str; 3] = ["Safari", "Firefox", "Arc"];

struct Place {
    label: String,
    app: &'static str,
    profile: Option<String>,
}

/// Each profile's folder and the name its owner knows it by.
fn profiles(state: &Value) -> Vec<(String, String)> {
    let list = state["profile"]["info_cache"].as_object();
    let label = |p: &Value| {
        let text = |field: &str| p[field].as_str().unwrap_or_default().to_string();
        match (text("name"), text("user_name")) {
            (name, email) if email.is_empty() || email == name => name,
            (name, email) => format!("{name} ({email})"),
        }
    };
    list.into_iter().flatten().map(|(folder, p)| (folder.clone(), label(p))).collect()
}

fn places() -> Vec<Place> {
    let Some(home) = std::env::var_os("HOME").filter(|_| cfg!(target_os = "macos")) else { return vec![] };
    let installed = |app: &str| {
        Path::new(&format!("/Applications/{app}.app")).exists()
            || Path::new(&home).join(format!("Applications/{app}.app")).exists()
    };
    let mut places = vec![];
    for (app, folder) in WITH_PROFILES.into_iter().filter(|(app, _)| installed(app)) {
        let file = Path::new(&home).join("Library/Application Support").join(folder).join("Local State");
        let state = std::fs::read(file).ok().and_then(|f| serde_json::from_slice(&f).ok()).unwrap_or_default();
        let found = profiles(&state);
        if found.is_empty() {
            places.push(Place { label: app.into(), app, profile: None });
        }
        for (folder, name) in found {
            places.push(Place { label: format!("{app}: {name}"), app, profile: Some(folder) });
        }
    }
    let others = OTHERS.into_iter().filter(|app| installed(app));
    places.extend(others.map(|app| Place { label: app.into(), app, profile: None }));
    places
}

/// Asks where to open the link. Without a terminal or a known browser, the printed link is enough.
pub fn offer(link: &str) -> io::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Ok(());
    }
    let places = places();
    if places.is_empty() {
        return Ok(());
    }
    println!("\nOpen it in:");
    for (i, place) in places.iter().enumerate() {
        println!("  {:>2}  {}", i + 1, place.label);
    }
    println!("  {:>2}  Copy the link", places.len() + 1);
    print!("Number: ");
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;

    let number = answer.trim().parse::<usize>().unwrap_or_default();
    if let Some(place) = number.checked_sub(1).and_then(|i| places.get(i)) {
        let mut open = Command::new("open");
        match &place.profile {
            Some(folder) => open.args(["-na", place.app, "--args", &format!("--profile-directory={folder}"), link]),
            None => open.args(["-a", place.app, link]),
        };
        open.status()?;
    } else if number == places.len() + 1 {
        let mut copy = Command::new("pbcopy").stdin(Stdio::piped()).spawn()?;
        copy.stdin.take().expect("stdin is piped").write_all(link.as_bytes())?;
        copy.wait()?;
        println!("Copied");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn profiles_show_their_account() {
        let state = json!({"profile": {"info_cache": {
            "Default": {"name": "Work", "user_name": "a@work.com"},
            "Profile 1": {"name": "Home", "user_name": ""}
        }}});
        let expected = [("Default", "Work (a@work.com)"), ("Profile 1", "Home")];
        assert_eq!(profiles(&state), expected.map(|(a, b)| (a.to_string(), b.to_string())));
        assert!(profiles(&json!(null)).is_empty());
    }
}
