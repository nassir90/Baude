//! Operators: the people who use Baude. Each has a key, a profile signed with it (name, colour, picture), and machines
//! that act for them, each with a certificate signed with the same key and by the machine itself.
//!
//! An operator's id is made from their key, so there's nothing to take on trust the first time: a profile or a
//! certificate either is that operator's or it isn't. Records pass through other people's hosts; a card that doesn't
//! check is left out, and a member whose record has come without its card is still whose it was (certs are kept).

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use baude_wire::{Outgoing, Request, types as wire};
use ring::{
    digest, hmac,
    rand::{SecureRandom, SystemRandom},
    signature::{Ed25519KeyPair, KeyPair},
};
use serde::{Deserialize, Serialize};

use crate::{
    access::Level,
    flag::Flag,
    mesh::signed_by,
    server::{Req, Server, failed},
    state::{is_id, new_id, now, read_kept, shorten, write_strict},
    wording::{say, say_with},
};

/// A picture's most bytes.
const PICTURE_MAX: usize = 256 * 1024;
/// How long an invitation's good for.
const INVITE_S: f64 = 86_400.0;
/// Invitations waiting at once, at most.
const INVITES_MAX: usize = 32;

/// An operator's profile, as they signed it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Profile {
    pub operator: String,
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    /// Its SHA-256, in hex.
    #[serde(default)]
    pub picture: Option<String>,
    #[serde(default)]
    pub at: f64,
}

/// "This member, with this key, acts for this operator", as they signed it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Cert {
    operator: String,
    member: String,
    key: String,
    #[serde(default)]
    at: f64,
}

/// A text and its signature.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct SignedText {
    text: String,
    sig: String,
}

/// A member's certificate as it's kept: signed by its operator, and by it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct KeptCert {
    cert: SignedText,
    taken: String,
}

/// operators.json: every operator known of, and every member's certificate.
#[derive(Default, Serialize, Deserialize)]
struct Kept {
    #[serde(default)]
    profiles: BTreeMap<String, SignedText>,
    #[serde(default)]
    certs: BTreeMap<String, KeptCert>,
}

/// An invitation made here, not yet used.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Invite {
    /// Its secret, base64url.
    secret: String,
    level: Level,
    until: f64,
    by: Option<String>,
}

/// An invitation's code: which host made it, how it's reached, and the secret that proves it's been given.
#[derive(Serialize, Deserialize)]
pub(crate) struct Code {
    v: u8,
    /// The member that made it.
    pub id: String,
    pub key: String,
    #[serde(default)]
    pub name: Option<String>,
    pub addresses: Vec<String>,
    pub invite: String,
    pub secret: String,
    pub until: f64,
}

/// The operators known here, their state its own: who a member acts for is known as its record's read, with no lock of
/// the host's (BaudeInternal#618). Its lock is never held outside a call, so it may be asked with any other held.
#[derive(Default)]
pub(crate) struct Operators {
    book: Mutex<Book>,
    /// Somebody's card changed: the chats said again, as whose they are may have.
    moved: Flag,
}

impl Operators {
    pub fn load(dir: &Path) -> Self {
        Self { book: Mutex::new(Book::load(dir)), moved: Flag::default() }
    }

    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Has a card changed since this was last asked?
    pub fn moved(&self) -> bool {
        self.moved.take()
    }

    pub fn begin(&self, member: &str) {
        self.book().begin(member);
    }

    pub fn keep(&self, known: impl Fn(&str) -> bool) {
        self.book().keep(known);
    }

    pub fn own(&self) -> Option<String> {
        self.book().own().map(str::to_owned)
    }

    pub fn of_member(&self, member: &str) -> Option<String> {
        self.book().of_member(member).map(str::to_owned)
    }

    pub fn profile(&self, operator: &str) -> Option<Profile> {
        self.book().profile(operator).cloned()
    }

    pub fn name(&self, operator: &str) -> String {
        self.book().name(operator)
    }

    pub fn machines(&self, operator: &str) -> Vec<String> {
        self.book().machines(operator)
    }

    pub fn shown(&self, operator: &str) -> Option<wire::Operator> {
        self.book().shown(operator)
    }

    pub fn roster(&self) -> Vec<wire::Operator> {
        self.book().roster()
    }

    pub fn card(&self, member: &str) -> Option<wire::OperatorCard> {
        self.book().card(member)
    }

    pub fn take(&self, member: &str, member_key: &str, card: &wire::OperatorCard) -> bool {
        let changed = self.book().take(member, member_key, card);
        if changed {
            self.moved.set();
        }
        changed
    }

    pub fn invited(&self, id: &str, said: &[u8], proof: &str) -> Option<Level> {
        self.book().invited(id, said, proof)
    }

    pub fn used(&self, id: &str) -> Option<(Level, Option<String>)> {
        self.book().used(id)
    }
}

/// What's known of them, and kept.
#[derive(Default)]
struct Book {
    dir: PathBuf,
    /// This machine's operator's key, if it was made here.
    key: Option<Ed25519KeyPair>,
    /// Who this machine acts for.
    own: Option<String>,
    kept: Kept,
    /// The kept, read: each profile and certificate checked as it was taken in.
    profiles: BTreeMap<String, Profile>,
    certs: BTreeMap<String, Cert>,
    invites: BTreeMap<String, Invite>,
}

/// The id of the operator with a key (base64): the first 16 bytes of its SHA-256, as a UUID.
pub(crate) fn id_of(key: &str) -> Option<String> {
    let key = STANDARD.decode(key).ok().filter(|k| k.len() == 32)?;
    let hash = digest::digest(&digest::SHA256, &key);
    let first: [u8; 16] = hash.as_ref()[..16].try_into().ok()?;
    Some(uuid::Builder::from_custom_bytes(first).into_uuid().to_string())
}

/// A colour as #RRGGBB, or none.
fn color(given: Option<&str>) -> Option<String> {
    given
        .filter(|c| c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_ascii_uppercase)
}

/// A name as it's shown: one line, with nothing that hides in it or turns the text round, 48 characters at most.
fn clean_name(name: &str) -> Option<String> {
    let plain: String = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(*c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}'))
        .collect();
    let name = crate::state::tidy(&plain, 48);
    (!name.trim().is_empty()).then(|| name.trim().to_owned())
}

fn hex_hash(bytes: &[u8]) -> String {
    hex::encode(digest::digest(&digest::SHA256, bytes))
}

/// A profile read from its signed text, if it's its operator's own.
fn profile_of(text: &str, sig: &str) -> Option<Profile> {
    let mut p: Profile = serde_json::from_str(text).ok()?;
    if id_of(&p.key).as_deref() != Some(p.operator.as_str()) || !signed_by(&p.key, text.as_bytes(), sig) {
        return None;
    }
    p.name = clean_name(&p.name).unwrap_or_else(|| shorten(&p.operator, 8));
    p.color = color(p.color.as_deref());
    p.picture = p.picture.filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    Some(p)
}

/// A card, checked for the member with this key: its operator's profile and its certificate.
fn checked(card: &wire::OperatorCard, member: &str, member_key: &str) -> Option<(Profile, Cert)> {
    let profile = profile_of(&card.profile, &card.profile_sig)?;
    let cert: Cert = serde_json::from_str(&card.cert).ok()?;
    let good = cert.operator == profile.operator
        && cert.member == member
        && cert.key == member_key
        && signed_by(&profile.key, card.cert.as_bytes(), &card.cert_sig);
    good.then_some((profile, cert))
}

/// Does a card check, for the member with this key, both its operator and it having signed it?
pub(crate) fn checks(card: &wire::OperatorCard, member: &str, member_key: &str) -> bool {
    checked(card, member, member_key).is_some()
        && card.taken.as_deref().is_some_and(|sig| signed_by(member_key, card.cert.as_bytes(), sig))
}

impl Book {
    pub fn load(dir: &Path) -> Self {
        let key = fs::read_to_string(dir.join("operator-key"))
            .ok()
            .and_then(|t| hex::decode(t.trim()).ok())
            .and_then(|seed| Ed25519KeyPair::from_seed_unchecked(&seed).ok());
        let kept: Kept = read_kept(&dir.join("operators.json")).unwrap_or_default();
        let profiles = kept.profiles.values().filter_map(|t| profile_of(&t.text, &t.sig)).map(|p| (p.operator.clone(), p)).collect();
        let certs = kept
            .certs
            .iter()
            .filter_map(|(member, k)| Some((member.clone(), serde_json::from_str::<Cert>(&k.cert.text).ok()?)))
            .collect();
        let invites: BTreeMap<String, Invite> = read_kept(&dir.join("operator-invites.json")).unwrap_or_default();
        Self { dir: dir.to_owned(), key, own: None, kept, profiles, certs, invites }
    }

    /// This machine's own id, once it's known: who it acts for is its own certificate's.
    pub fn begin(&mut self, member: &str) {
        self.own = self.of_member(member).map(str::to_owned);
    }

    /// The certificates of the members that aren't known any more let go of: whoever comes by an id next isn't who it was.
    pub fn keep(&mut self, known: impl Fn(&str) -> bool) {
        let had = self.kept.certs.len();
        self.kept.certs.retain(|member, _| known(member));
        self.certs.retain(|member, _| known(member));
        if self.kept.certs.len() != had
            && let Err(issue) = self.save()
        {
            eprintln!("operators: {issue}");
        }
    }

    /// Who this machine acts for.
    pub fn own(&self) -> Option<&str> {
        self.own.as_deref()
    }

    /// Is this machine's operator's key here (they change their profile and claim machines from it)?
    pub fn has_key(&self) -> bool {
        self.key.is_some()
    }

    /// Who a member acts for.
    pub fn of_member(&self, member: &str) -> Option<&str> {
        let cert = self.certs.get(member)?;
        self.profiles.contains_key(&cert.operator).then_some(cert.operator.as_str())
    }

    pub fn profile(&self, operator: &str) -> Option<&Profile> {
        self.profiles.get(operator)
    }

    pub fn name(&self, operator: &str) -> String {
        self.profiles.get(operator).map_or_else(|| shorten(operator, 8), |p| p.name.clone())
    }

    /// The members that act for an operator, of those known here.
    pub fn machines(&self, operator: &str) -> Vec<String> {
        self.certs.iter().filter(|(_, c)| c.operator == operator).map(|(m, _)| m.clone()).collect()
    }

    pub fn shown(&self, operator: &str) -> Option<wire::Operator> {
        let p = self.profiles.get(operator)?;
        Some(wire::Operator {
            id: p.operator.clone(),
            name: p.name.clone(),
            color: Some(p.color.clone()),
            picture: Some(p.picture.clone()),
            key: Some(p.key.clone()),
            machines: Some(self.machines(operator)),
        })
    }

    /// Every operator known here, this machine's own first, then by name.
    pub fn roster(&self) -> Vec<wire::Operator> {
        let mut all: Vec<wire::Operator> = self.profiles.keys().filter_map(|id| self.shown(id)).collect();
        all.sort_by_key(|o| (Some(o.id.as_str()) != self.own(), o.name.to_lowercase(), o.id.clone()));
        all
    }

    /// A member's card, to pass on with its record.
    pub fn card(&self, member: &str) -> Option<wire::OperatorCard> {
        let kept = self.kept.certs.get(member)?;
        let profile = self.kept.profiles.get(self.of_member(member)?)?;
        Some(wire::OperatorCard {
            profile: profile.text.clone(),
            profile_sig: profile.sig.clone(),
            cert: kept.cert.text.clone(),
            cert_sig: kept.cert.sig.clone(),
            taken: Some(kept.taken.clone()),
        })
    }

    fn save(&self) -> Result<(), String> {
        crate::atomic::write_json(
            &self.dir.join("operators.json"),
            &self.kept,
            Some(1),
            crate::atomic::Options { mode: None, strict: true },
        )
        .map(|_| ())
        .map_err(|e| format!("operators.json: {e}"))
    }

    fn save_invites(&self) -> Result<(), String> {
        let text = crate::atomic::dumps(&self.invites, None);
        write_strict(&self.dir.join("operator-invites.json"), &text, Some(0o600)).map_err(|e| format!("operator-invites.json: {e}"))
    }

    /// A member's card taken in, if it checks (its key: the one pinned for it): whether what's known changed. The newest
    /// profile and certificate stay; an older one, or none, changes nothing.
    pub fn take(&mut self, member: &str, member_key: &str, card: &wire::OperatorCard) -> bool {
        let Some((profile, cert)) = checked(card, member, member_key) else { return false };
        let Some(taken) = card.taken.as_deref().filter(|sig| signed_by(member_key, card.cert.as_bytes(), sig)) else {
            return false;
        };
        let mut changed = false;
        if self.profiles.get(&profile.operator).is_none_or(|had| profile.at > had.at) {
            self.kept.profiles.insert(
                profile.operator.clone(),
                SignedText { text: card.profile.clone(), sig: card.profile_sig.clone() },
            );
            self.profiles.insert(profile.operator.clone(), profile);
            changed = true;
        }
        if self.certs.get(member).is_none_or(|had| cert.at > had.at) {
            self.kept.certs.insert(
                member.to_owned(),
                KeptCert { cert: SignedText { text: card.cert.clone(), sig: card.cert_sig.clone() }, taken: taken.to_owned() },
            );
            self.certs.insert(member.to_owned(), cert);
            changed = true;
        }
        if changed && let Err(issue) = self.save() {
            eprintln!("operators: {issue}");
        }
        changed
    }

    /// A card for a member, signed with the operator's key here (its own signature still to be added).
    fn sign_for(&self, member: &str, member_key: &str) -> Option<wire::OperatorCard> {
        let key = self.key.as_ref()?;
        let own = id_of(&STANDARD.encode(key.public_key().as_ref()))?;
        let profile = self.kept.profiles.get(&own)?;
        let cert = Cert { operator: own, member: member.to_owned(), key: member_key.to_owned(), at: now() };
        let cert = serde_json::to_string(&cert).ok()?;
        Some(wire::OperatorCard {
            profile: profile.text.clone(),
            profile_sig: profile.sig.clone(),
            cert_sig: STANDARD.encode(key.sign(cert.as_bytes()).as_ref()),
            cert,
            taken: None,
        })
    }

    /// The operator's key made here, if there's none.
    fn make_key(&mut self) -> Result<(), String> {
        if self.key.is_some() {
            return Ok(());
        }
        let mut seed = [0u8; 32];
        SystemRandom::new().fill(&mut seed).map_err(|_| "no random numbers".to_owned())?;
        let key = Ed25519KeyPair::from_seed_unchecked(&seed).map_err(|_| "not a key".to_owned())?;
        write_strict(&self.dir.join("operator-key"), hex::encode(seed).as_bytes(), Some(0o600))
            .map_err(|e| format!("operator-key: {e}"))?;
        self.key = Some(key);
        Ok(())
    }

    /// Their profile, signed anew.
    fn sign_profile(&mut self, name: String, color: Option<String>, picture: Option<String>) -> Result<String, String> {
        let key = self.key.as_ref().ok_or_else(|| say("operators.no_key", &[]))?;
        let public = STANDARD.encode(key.public_key().as_ref());
        let operator = id_of(&public).ok_or("not a key")?;
        let at = self.profiles.get(&operator).map_or(0.0, |p| p.at + 0.001).max(now());
        let profile = Profile { operator: operator.clone(), key: public, name, color, picture, at };
        let text = serde_json::to_string(&profile).map_err(|e| e.to_string())?;
        let sig = STANDARD.encode(key.sign(text.as_bytes()).as_ref());
        self.kept.profiles.insert(operator.clone(), SignedText { text, sig });
        self.profiles.insert(operator.clone(), profile);
        Ok(operator)
    }

    fn picture_path(&self, hash: &str) -> PathBuf {
        self.dir.join("operator-pictures").join(hash)
    }

    /// A picture's bytes, kept under its hash.
    pub fn picture(&self, hash: &str) -> Option<Vec<u8>> {
        fs::read(self.picture_path(hash)).ok().filter(|b| hex_hash(b) == hash)
    }

    /// A picture kept, if it's one (a PNG or a JPEG no larger than PICTURE_MAX): its hash.
    pub fn keep_picture(&self, bytes: &[u8]) -> Result<String, String> {
        let known = bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(&[0xff, 0xd8, 0xff]);
        if !known || bytes.len() > PICTURE_MAX {
            return Err(say("operators.bad_picture", &[]));
        }
        let hash = hex_hash(bytes);
        fs::create_dir_all(self.dir.join("operator-pictures")).map_err(|e| e.to_string())?;
        crate::state::write_atomic(&self.picture_path(&hash), bytes).map_err(|e| e.to_string())?;
        Ok(hash)
    }

    /// An invitation used: what it lets the one who has it do, if its proof is right. Kept until used() ends it.
    pub fn invited(&mut self, id: &str, said: &[u8], proof: &str) -> Option<Level> {
        let at = now();
        self.invites.retain(|_, i| i.until > at);
        let invite = self.invites.get(id)?;
        let secret = URL_SAFE_NO_PAD.decode(&invite.secret).ok()?;
        let key = hmac::Key::new(hmac::HMAC_SHA256, &secret);
        hmac::verify(&key, said, &STANDARD.decode(proof).ok()?).ok()?;
        Some(invite.level)
    }

    /// An invitation ended: the level it gives and who made it (None: it was used already).
    pub fn used(&mut self, id: &str) -> Option<(Level, Option<String>)> {
        let invite = self.invites.remove(id)?;
        if let Err(issue) = self.save_invites() {
            eprintln!("operators: {issue}");
        }
        Some((invite.level, invite.by))
    }
}

/// What the one who has an invitation proves it by, over the meeting it's used in.
pub(crate) fn invite_proof(secret: &str, said: &[u8]) -> Option<String> {
    let secret = URL_SAFE_NO_PAD.decode(secret).ok()?;
    let key = hmac::Key::new(hmac::HMAC_SHA256, &secret);
    Some(STANDARD.encode(hmac::sign(&key, said).as_ref()))
}

/// An invitation's code, read (None: it isn't one).
pub(crate) fn read_code(code: &str) -> Option<Code> {
    let text = URL_SAFE_NO_PAD.decode(code.split_whitespace().collect::<String>()).ok()?;
    serde_json::from_slice::<Code>(&text).ok().filter(|c| c.v == 1 && is_id(&c.id) && !c.addresses.is_empty())
}

/// This machine acts for the operator of a card, from now on: its own signature added, and its record said again.
fn take_own(server: &mut Server, card: wire::OperatorCard) -> Result<(), String> {
    let member = server.id().to_owned();
    let (key, taken) = {
        let mesh = server.mesh.state();
        (mesh.public_key(), mesh.sign(card.cert.as_bytes()))
    };
    let card = wire::OperatorCard { taken: Some(taken), ..card };
    if checked(&card, &member, &key).is_none() {
        return Err(say("operators.bad_card", &[]));
    }
    server.operators.take(&member, &key, &card);
    server.operators.begin(&member);
    changed(server);
    Ok(())
}

/// Who operates what has changed: the access rules follow it, and it's said again to the apps and the mesh.
pub(crate) fn changed(server: &mut Server) {
    server.access.owner = server.operators.own();
    crate::policy::hold(server);
    server.info_dirty.set();
    server.dirty = true;
    server.mesh.state().publish();
}

/// The operators' own ops (None: not one of them). Which connection may ask each is access::needs'.
pub(crate) fn handle(server: &mut Server, conn: u64, request: &Request) -> Option<Outgoing> {
    let req = Some(request.req().cloned());
    let answer = match request {
        Request::OperatorSet(asked) => set(server, req.clone(), asked),
        Request::OperatorClaim(asked) => claim(server, conn, req.clone(), asked),
        Request::OperatorPicture(asked) => Ok(picture(server, req.clone(), &asked.operator)),
        Request::OperatorInvite(asked) => invite(server, conn, req.clone(), asked),
        _ => return None,
    };
    Some(answer.unwrap_or_else(|why| failed(req, why).into()))
}

fn shown_reply(server: &Server, req: Req, operator: &str) -> Result<Outgoing, String> {
    let operator = server.operators.shown(operator).ok_or_else(|| say("operators.unknown", &[]))?;
    Ok(wire::OperatorReply { req, operator, ..Default::default() }.into())
}

fn set(server: &mut Server, req: Req, asked: &wire::OperatorSet) -> Result<Outgoing, String> {
    let had = server.operators.own();
    if had.is_some() && !server.operators.book().has_key() {
        return Err(say("operators.no_key", &[]));
    }
    let was = had.as_deref().and_then(|id| server.operators.profile(id));
    let name = match &asked.name {
        Some(name) => clean_name(name).ok_or_else(|| say("operators.no_name", &[]))?,
        None => was.as_ref().map(|p| p.name.clone()).ok_or_else(|| say("operators.no_name", &[]))?,
    };
    let color = match &asked.color {
        Some(given) => color(given.as_deref()),
        None => was.as_ref().and_then(|p| p.color.clone()),
    };
    let picture = match asked.picture.as_deref() {
        Some("") => None,
        Some(data) => {
            let bytes = STANDARD.decode(data).map_err(|_| say("operators.bad_picture", &[]))?;
            Some(server.operators.book().keep_picture(&bytes)?)
        }
        None => was.as_ref().and_then(|p| p.picture.clone()),
    };
    let id = {
        let mut book = server.operators.book();
        book.make_key()?;
        let id = book.sign_profile(name, color, picture)?;
        book.save()?;
        id
    };
    if had.is_none() {
        let key = server.mesh.state().public_key();
        let card = server.operators.book().sign_for(server.id(), &key).ok_or_else(|| say("operators.no_key", &[]))?;
        take_own(server, card)?;
    } else {
        changed(server);
    }
    shown_reply(server, req, &id)
}

/// A machine made this machine's operator's: its card signed here (member), or one signed elsewhere taken here (card).
fn claim(server: &mut Server, conn: u64, req: Req, asked: &wire::OperatorClaim) -> Result<Outgoing, String> {
    if let Some(card) = &asked.card {
        let own = server.operators.own();
        let of = profile_of(&card.profile, &card.profile_sig).ok_or_else(|| say("operators.bad_card", &[]))?;
        // (through the mesh: only by that operator, and only while this machine is nobody's)
        if let Some(origin) = server.connections.get(&conn).and_then(|c| c.origin.as_ref()) {
            if own.as_deref().is_some_and(|own| own != of.operator) {
                return Err(say("operators.taken", &[]));
            }
            if origin.chat || server.access.who(origin) != Some(of.operator.as_str()) {
                return Err(say("operators.not_yours", &[]));
            }
        }
        take_own(server, card.clone())?;
        return shown_reply(server, req, &of.operator);
    }
    // (signed for a member: the card goes to it by operator_claim, from the app that asked)
    let member = asked.member.as_deref().filter(|m| is_id(m)).ok_or_else(|| say("operators.unknown_machine", &[]))?;
    let key = server.mesh.state().pinned(member).map(str::to_owned).ok_or_else(|| say("operators.unknown_machine", &[]))?;
    if server.operators.of_member(member).is_some_and(|o| Some(o) != server.operators.own()) {
        return Err(say("operators.taken", &[]));
    }
    let card = server.operators.book().sign_for(member, &key).ok_or_else(|| say("operators.no_key", &[]))?;
    let id = server.operators.own().unwrap_or_default();
    let operator = server.operators.shown(&id).ok_or_else(|| say("operators.unknown", &[]))?;
    Ok(wire::OperatorReply { req, operator, card: Some(card), ..Default::default() }.into())
}

fn picture(server: &Server, req: Req, operator: &str) -> Outgoing {
    let hash = server.operators.profile(operator).and_then(|p| p.picture);
    let bytes = hash.as_deref().and_then(|h| server.operators.book().picture(h));
    wire::OperatorPictureReply {
        req,
        operator: operator.to_owned(),
        picture: Some(bytes.map(|b| STANDARD.encode(b))),
        hash: Some(hash),
        ..Default::default()
    }
    .into()
}

fn invite(server: &mut Server, conn: u64, req: Req, asked: &wire::OperatorInvite) -> Result<Outgoing, String> {
    if server.operators.own().is_none() {
        return Err(say("operators.none_yet", &[]));
    }
    let (key, addresses) = {
        let mesh = server.mesh.state();
        (mesh.public_key(), mesh.addresses.clone())
    };
    if addresses.is_empty() {
        return Err(say("operators.no_address", &[]));
    }
    let at = now();
    let mut secret = [0u8; 16];
    SystemRandom::new().fill(&mut secret).map_err(|_| "no random numbers".to_owned())?;
    let (id, secret, until) = (new_id(), URL_SAFE_NO_PAD.encode(secret), (at + INVITE_S).floor());
    let by = server.connections.get(&conn).map(|c| match &c.origin {
        Some(o) => server.access.who(o).map(str::to_owned),
        None => server.operators.own(),
    });
    let invite = Invite { secret: secret.clone(), level: Level::of(&asked.level), until, by: by.flatten() };
    {
        let mut book = server.operators.book();
        book.invites.retain(|_, i| i.until > at);
        if book.invites.len() >= INVITES_MAX {
            return Err(say("operators.many_invites", &[]));
        }
        book.invites.insert(id.clone(), invite);
        book.save_invites()?;
    }
    let code = Code {
        v: 1,
        id: server.id().to_owned(),
        key,
        name: Some(server.name().to_owned()),
        addresses,
        invite: id,
        secret,
        until,
    };
    let code = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&code).map_err(|e| e.to_string())?);
    Ok(wire::OperatorInvited { req, code, until: Some(crate::state::number(until)), ..Default::default() }.into())
}

/// What an invitation that can't be used says.
pub(crate) fn not_joined(why: &str) -> String {
    say_with("operators.not_joined", &[("why", why.into())])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) struct Machine {
        pub id: String,
        pub key: Ed25519KeyPair,
    }

    impl Machine {
        pub fn new(id: &str, seed: u8) -> Self {
            Self { id: id.into(), key: Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap() }
        }

        pub fn public(&self) -> String {
            STANDARD.encode(self.key.public_key().as_ref())
        }

        fn takes(&self, card: wire::OperatorCard) -> wire::OperatorCard {
            let taken = STANDARD.encode(self.key.sign(card.cert.as_bytes()).as_ref());
            wire::OperatorCard { taken: Some(taken), ..card }
        }
    }

    const MAC: &str = "11111111-1111-4111-8111-111111111111";
    const PHONE: &str = "22222222-2222-4222-8222-222222222222";

    /// An operator with a key of their own, kept in dir.
    fn made(dir: &Path, name: &str) -> (Book, String) {
        let mut ops = Book::load(dir);
        ops.make_key().unwrap();
        let id = ops.sign_profile(name.into(), color(Some("#3b82f6")), None).unwrap();
        ops.save().unwrap();
        (ops, id)
    }

    /// An operator's card for their machine is taken by another host, and only as it was signed.
    #[test]
    fn a_card_is_taken_only_as_its_operator_and_machine_signed_it() {
        let (ada_dir, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (ada, id) = made(ada_dir.path(), "Ada");
        let mac = Machine::new(MAC, 1);
        let card = mac.takes(ada.sign_for(MAC, &mac.public()).unwrap());
        let mut host = Book::load(dir.path());
        let refused = |host: &mut Book, member: &str, key: &str, card: &wire::OperatorCard| {
            assert!(!host.take(member, key, card));
            assert_eq!(host.of_member(member), None);
        };
        let other = Machine::new(PHONE, 2);
        refused(&mut host, PHONE, &other.public(), &card); // another member's
        refused(&mut host, MAC, &other.public(), &card); // not the key it's pinned by
        let renamed = wire::OperatorCard { profile: card.profile.replace("Ada", "Eve"), ..card.clone() };
        refused(&mut host, MAC, &mac.public(), &renamed);
        let untaken = wire::OperatorCard { taken: None, ..card.clone() };
        refused(&mut host, MAC, &mac.public(), &untaken); // the machine never agreed
        assert!(host.take(MAC, &mac.public(), &card));
        assert_eq!(host.of_member(MAC), Some(id.as_str()));
        assert_eq!(host.name(&id), "Ada");
        assert!(!host.take(MAC, &mac.public(), &card), "the same again changes nothing");
        assert_eq!(Book::load(dir.path()).of_member(MAC), Some(id.as_str()), "kept");
        // (its key forgotten: whoever comes by its id next isn't Ada's)
        host.keep(|member| member != MAC);
        assert_eq!(host.of_member(MAC), None);
        assert_eq!(Book::load(dir.path()).of_member(MAC), None);
    }

    /// Nobody else can say they're an operator: the id is the key's.
    #[test]
    fn an_operators_id_is_their_keys() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (ada, ada_id) = made(a.path(), "Ada");
        let (eve, _) = made(b.path(), "Ada");
        let mac = Machine::new(MAC, 1);
        let forged = {
            let card = eve.sign_for(MAC, &mac.public()).unwrap();
            let mut profile: Profile = serde_json::from_str(&card.profile).unwrap();
            profile.operator = ada_id.clone();
            let text = serde_json::to_string(&profile).unwrap();
            let sig = STANDARD.encode(eve.key.as_ref().unwrap().sign(text.as_bytes()).as_ref());
            mac.takes(wire::OperatorCard { profile: text, profile_sig: sig, ..card })
        };
        let dir = tempfile::tempdir().unwrap();
        let mut host = Book::load(dir.path());
        assert!(!host.take(MAC, &mac.public(), &forged));
        assert!(host.take(MAC, &mac.public(), &mac.takes(ada.sign_for(MAC, &mac.public()).unwrap())));
    }

    /// An invitation is good once, for whoever has its secret, until it runs out.
    #[test]
    fn an_invitation_is_used_once_by_who_has_its_secret() {
        let dir = tempfile::tempdir().unwrap();
        let mut ops = Book::load(dir.path());
        let secret = URL_SAFE_NO_PAD.encode([7u8; 16]);
        let invite = |until| Invite { secret: secret.clone(), level: Level::BaudeRead, until, by: None };
        ops.invites.insert("one".into(), invite(now() + 60.0));
        ops.invites.insert("old".into(), invite(now() - 1.0));
        let proof = invite_proof(&secret, b"this meeting").unwrap();
        assert_eq!(ops.invited("one", b"another meeting", &proof), None);
        assert_eq!(ops.invited("one", b"this meeting", &invite_proof(&URL_SAFE_NO_PAD.encode([8u8; 16]), b"this meeting").unwrap()), None);
        assert_eq!(ops.invited("old", b"this meeting", &proof), None, "run out");
        assert_eq!(ops.invited("one", b"this meeting", &proof), Some(Level::BaudeRead));
        assert!(ops.used("one").is_some());
        assert_eq!(ops.invited("one", b"this meeting", &proof), None, "once");
    }

    #[test]
    fn a_name_has_nothing_hidden_in_it() {
        assert_eq!(clean_name(" Ada\u{202e}\u{200b}\nL "), Some("AdaL".into()));
        assert_eq!(clean_name("\u{200b} "), None);
        assert_eq!(color(Some("#3b82f6")), Some("#3B82F6".into()));
        assert_eq!(color(Some("red")), None);
    }
}
