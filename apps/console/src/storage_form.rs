//! What the dialog about storage says, and what it means.

use jiff::{Timestamp, tz::TimeZone};
use rw_cloud::{ServerKey, StorageKind, StorageSettings};
use rw_console::{Secret, Sending, SendingSettings};

use crate::{
    recording_words::moment,
    ui::{StorageForm, StoreState},
};

/// In the order of the dialog.
const KINDS: [Option<StorageKind>; 7] = [
    None,
    Some(StorageKind::S3),
    Some(StorageKind::Google),
    Some(StorageKind::Azure),
    Some(StorageKind::WebDav),
    Some(StorageKind::Sftp),
    Some(StorageKind::Ftps),
];
/// In kilobytes per second.
const SPEEDS: std::ops::RangeInclusive<u32> = 10..=1_000_000;
const USUAL_SPEED: u32 = 1000;

pub fn form_of(settings: &SendingSettings) -> StorageForm {
    let storage = &settings.storage;
    let key = ServerKey::read(&storage.server_key);
    let key_file = storage.key_file.as_ref().map(|file| file.display().to_string());
    let kind = KINDS.iter().position(|kind| *kind == storage.kind);
    StorageForm {
        kind: kind.unwrap_or_default() as i32,
        which: i32::from(settings.is_on() && settings.since.is_none()),
        address: storage.address.as_str().into(),
        region: storage.region.as_str().into(),
        bucket: storage.bucket.as_str().into(),
        user: storage.user.as_str().into(),
        folder: storage.folder.as_str().into(),
        way_in: i32::from(key_file.is_some()),
        key_file: key_file.unwrap_or_default().into(),
        confirmed: key.is_some(),
        server_key: key.map(|key| key.fingerprint()).unwrap_or_default().into(),
        limited: storage.fastest.is_some(),
        speed: storage.fastest.unwrap_or(USUAL_SPEED).to_string().into(),
    }
}

/// The storage as far as it is filled in. Whatever belongs to another kind is left out.
/// `key` is what the server has shown.
pub fn storage_of(form: &StorageForm, key: Option<&ServerKey>) -> StorageSettings {
    let kind = KINDS.get(form.kind as usize).copied().flatten();
    let Some(kind) = kind else { return StorageSettings::default() };
    let is = |kinds: &[StorageKind]| kinds.contains(&kind);
    let some =
        |is_wanted: bool, text: &str| if is_wanted { text.to_owned() } else { String::new() };
    let key_file = form.key_file.trim().trim_matches('"');
    let has_key_file = kind == StorageKind::Sftp && form.way_in == 1 && !key_file.is_empty();
    let is_confirmed = kind == StorageKind::Sftp && form.confirmed;
    let key = key.filter(|_| is_confirmed).map(|key| key.0.clone());
    StorageSettings {
        kind: Some(kind),
        address: some(kind != StorageKind::Google, &form.address),
        region: some(kind == StorageKind::S3, &form.region),
        bucket: some(is(&[StorageKind::S3, StorageKind::Google]), &form.bucket),
        user: some(kind != StorageKind::Azure, &form.user),
        folder: form.folder.to_string(),
        key_file: has_key_file.then(|| key_file.into()),
        server_key: key.unwrap_or_default(),
        fastest: form.limited.then(|| form.speed.trim().parse().ok()).flatten(),
    }
}

/// What the dialog says, with the secret if a new one was typed.
pub fn read(
    form: &StorageForm,
    key: Option<&ServerKey>,
    typed: &str,
    before: &SendingSettings,
    now: Timestamp,
) -> Result<(SendingSettings, Option<Secret>), String> {
    let mut storage = storage_of(form, key);
    if storage.kind.is_none() {
        // Nothing about the account stays here.
        return Ok((SendingSettings::default(), Some(Secret::default())));
    }
    let is_speed = storage.fastest.is_some_and(|speed| SPEEDS.contains(&speed));
    if form.limited && !is_speed {
        let (least, most) = (SPEEDS.start(), SPEEDS.end());
        return Err(format!("The speed can be {least} to {most} kilobytes a second."));
    }
    if storage.kind == Some(StorageKind::Sftp) && form.way_in == 1 && storage.key_file.is_none() {
        return Err("Choose the file with your key.".into());
    }
    let mut secret = Secret::new(typed);
    storage.tidy(&mut secret);
    // Whatever waits for the storage still does if only the storage has changed.
    let since = (form.which == 0).then(|| before.since.filter(|_| before.is_on()).unwrap_or(now));
    Ok((SendingSettings { since, storage }, (!secret.is_empty()).then_some(secret)))
}

/// How things stand, and whether it's about a problem. Empty if there is nothing to say.
pub fn sentence(sending: &Sending, place: &str, at: Timestamp, zone: &TimeZone) -> (String, bool) {
    let count = sending.waiting();
    let some = match count {
        1 => "1 recording".to_owned(),
        count => format!("{count} recordings"),
    };
    let (is, has) = if count == 1 { ("is", "isn't") } else { ("are", "aren't") };
    match &sending.problem {
        _ if !sending.is_on || count == 0 => (String::new(), false),
        Some(problem) => {
            let problem = problem.trim_end_matches('.');
            let next = sending.again.map(|again| moment(again, at, zone));
            let next = next.map(|next| next.trim_start_matches("Today ").to_owned());
            let next = next.map_or_else(String::new, |next| format!(" Next try at {next}."));
            (format!("{some} {has} at {place} yet: {problem}.{next}"), true)
        }
        None => (format!("{some} {is} on the way to {place}."), false),
    }
}

/// What the list says about one recording.
pub fn state(state: Option<&rw_console::SendState>) -> (StoreState, Option<String>) {
    use rw_console::SendState::{Going, Here, Sent, Waiting};
    match state {
        None | Some(Here) => (StoreState::None, None),
        Some(Waiting) => (StoreState::Waiting, Some("waiting to be sent".into())),
        Some(Going { sent, of }) => {
            let percent = (sent * 100).checked_div(*of).unwrap_or_default();
            (StoreState::Going, Some(format!("{percent}% sent")))
        }
        Some(Sent { place, .. }) => (StoreState::There, Some(format!("also at {place}"))),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use rw_console::SendState;

    use super::*;

    const KEY: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";

    fn at(time: &str) -> Timestamp {
        time.parse().unwrap()
    }

    fn all(kind: i32) -> StorageForm {
        StorageForm {
            kind,
            which: 0,
            address: " files.school.example ".into(),
            region: "eu-west-2".into(),
            bucket: "hill".into(),
            user: "room12".into(),
            folder: "Room 12".into(),
            way_in: 1,
            key_file: "\"C:\\Keys\\room12\"".into(),
            server_key: "SHA256:…".into(),
            confirmed: true,
            limited: true,
            speed: "500".into(),
        }
    }

    #[test]
    fn every_kind_keeps_only_its_own_fields() {
        let now = at("2026-12-30T10:00:00Z");
        let key = ServerKey::read(KEY).unwrap();
        for (index, kind) in KINDS.iter().enumerate().skip(1) {
            let before = SendingSettings::default();
            let form = all(index as i32);
            let (settings, secret) = read(&form, Some(&key), " s3cret ", &before, now).unwrap();
            let storage = &settings.storage;
            let kind = kind.unwrap();
            assert_eq!((storage.kind, settings.since), (Some(kind), Some(now)));
            assert_eq!(secret, Some(Secret::new("s3cret")));
            let is_sftp = kind == StorageKind::Sftp;
            assert_eq!(storage.server_key.is_empty(), !is_sftp, "{kind:?}");
            assert_eq!(storage.key_file.is_some(), is_sftp, "{kind:?}");
            assert_eq!(storage.region.is_empty(), kind != StorageKind::S3, "{kind:?}");
            assert_eq!(storage.address.is_empty(), kind == StorageKind::Google, "{kind:?}");
            assert_eq!(storage.user.is_empty(), kind == StorageKind::Azure, "{kind:?}");
            assert_eq!((storage.folder.as_str(), storage.fastest), ("Room 12", Some(500)));
            // And comes back into the dialog as it was.
            let shown = form_of(&settings);
            let again = read(&shown, Some(&key), "", &settings, at("2026-12-31T10:00:00Z"));
            assert_eq!(again.unwrap(), (settings, None), "{kind:?}");
        }
    }

    #[test]
    fn what_is_missing_is_told() {
        let (now, before) = (at("2026-12-30T10:00:00Z"), SendingSettings::default());
        let read = |form: StorageForm| read(&form, None, "", &before, now);
        let slow = read(StorageForm { speed: "5".into(), ..all(1) }).unwrap_err();
        assert_eq!(slow, "The speed can be 10 to 1000000 kilobytes a second.");
        assert_eq!(read(StorageForm { speed: "fast".into(), ..all(1) }).unwrap_err(), slow);
        let no_file = read(StorageForm { key_file: " ".into(), ..all(5) }).unwrap_err();
        assert_eq!(no_file, "Choose the file with your key.");
        // Only what somebody has confirmed counts.
        let key = ServerKey::read(KEY);
        assert!(!storage_of(&all(5), key.as_ref()).server_key.is_empty());
        let unsure = StorageForm { confirmed: false, ..all(5) };
        assert!(storage_of(&unsure, key.as_ref()).server_key.is_empty());
    }

    #[test]
    fn switching_it_off_leaves_nothing_behind() {
        let now = at("2026-12-30T10:00:00Z");
        let before = SendingSettings { since: Some(now), storage: storage_of(&all(1), None) };
        let (settings, secret) = read(&all(0), None, "x", &before, now).unwrap();
        assert_eq!((settings, secret), (SendingSettings::default(), Some(Secret::default())));
        // By hand, nothing goes by itself. Later, only what is new does.
        let by_hand = StorageForm { which: 1, ..all(1) };
        let (by_hand, _) = read(&by_hand, None, "", &before, now).unwrap();
        assert!(by_hand.is_on() && by_hand.since.is_none() && form_of(&by_hand).which == 1);
        let later = at("2027-01-05T10:00:00Z");
        assert_eq!(read(&all(1), None, "", &by_hand, later).unwrap().0.since, Some(later));
        assert_eq!(read(&all(2), None, "", &before, later).unwrap().0.since, Some(now));
    }

    #[test]
    fn it_says_what_is_waiting_and_why() {
        let now = at("2026-12-30T10:00:00Z");
        let going = SendState::Going { sent: 30, of: 90 };
        let sent = SendState::Sent { at: now, place: "hill".into() };
        let states =
            HashMap::from([(1, SendState::Waiting), (2, going.clone()), (3, sent.clone())]);
        let mut sending = Sending { is_on: true, states, ..Sending::default() };
        let say = |sending: &Sending| sentence(sending, "hill", now, &TimeZone::UTC);
        assert_eq!(say(&sending), ("2 recordings are on the way to hill.".into(), false));
        sending.states.remove(&2);
        sending.problem = Some("the server is too busy (503)".into());
        sending.again = Some(at("2026-12-30T10:02:00Z"));
        let text =
            "1 recording isn't at hill yet: the server is too busy (503). Next try at 10:02.";
        assert_eq!(say(&sending), (text.into(), true));
        assert_eq!(say(&Sending::default()), (String::new(), false));

        assert_eq!(state(Some(&going)), (StoreState::Going, Some("33% sent".into())));
        assert_eq!(state(Some(&sent)), (StoreState::There, Some("also at hill".into())));
        assert_eq!(state(None), (StoreState::None, None));
        let empty = SendState::Going { sent: 0, of: 0 };
        assert_eq!(state(Some(&empty)).1.unwrap(), "0% sent");
    }
}
