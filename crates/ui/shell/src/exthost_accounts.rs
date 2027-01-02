//! Secrets of extensions, and the accounts extensions sign in to. A secret is in the system's
//! keychain; only its name is on disk. Tests have neither: theirs are gone with the window.
use crate::{
    dialog::{DialogButton, DialogIcon, DialogSpec},
    documents::update_workbench,
    extensions::Extensions,
    workbench::Workbench,
};
use futures::future::BoxFuture;
use gpui::{App, Context, Global, Window};
use nv_extensions::{ExtensionId, Memory};
use nv_exthost::{Arg, CallError, Host, Reply, Responder};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

struct Keychain;
impl Global for Keychain {}

/// Has secrets go to the system's keychain.
pub fn enable_keychain(cx: &mut App) {
    cx.set_global(Keychain);
}

/// The secrets of a window without a keychain.
pub(crate) type Held = HashMap<String, String>;

/// A way to sign in that an extension offers.
struct SignIn {
    label: String,
}

/// What the running extensions offer to sign in with.
#[derive(Default)]
pub(crate) struct Accounts {
    all: HashMap<String, SignIn>,
    /// Which extension may use whose accounts: asked once while the host runs.
    allowed: HashSet<(String, String)>,
}

fn failed(why: String) -> Reply {
    let error = json!({"$isError": true, "name": "Error", "message": why, "stack": ""});
    Reply::Error(Some(error))
}

/// Where the keychain has secret `key` of extension `id`.
fn address(id: &ExtensionId, key: &str) -> String {
    format!("notvscode://{}/{key}", id.key())
}

/// A call whose answer is JSON.
fn call(
    host: &Host,
    method: &str,
    args: Vec<Value>,
) -> BoxFuture<'static, Result<Value, CallError>> {
    let args = args.into_iter().map(Arg::Json).collect();
    let call = host.call("ExtHostAuthentication", method, args);
    Box::pin(async move {
        match call.await? {
            Reply::Json(v) | Reply::JsonWithBuffers(v, _) => Ok(v),
            Reply::Empty | Reply::Bytes(_) => Ok(Value::Null),
            Reply::Error(e) => Err(CallError::Failed(e)),
        }
    })
}

fn passed(result: Result<Value, CallError>) -> Reply {
    match result {
        Ok(Value::Null) => Reply::Empty,
        Ok(v) => Reply::Json(v),
        Err(CallError::Failed(e)) => Reply::Error(e),
        Err(why) => failed(why.to_string()),
    }
}

/// A request for a session (`authentication.getSession`).
struct Wanted {
    provider: String,
    scopes: Value,
    /// The extension that asks, and its name.
    who: String,
    name: String,
    account: Value,
    create: bool,
    anew: bool,
}

impl Workbench {
    fn secret_names(&self, cx: &App) -> Option<Memory> {
        let all = cx.try_global::<Extensions>()?;
        Some(Memory::new(all.data(), None))
    }

    /// Takes a call about secrets or accounts; gives back `to` when it is neither.
    pub(crate) fn exthost_account(
        &mut self,
        actor: &str,
        method: &str,
        args: &[Arg],
        to: Responder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Responder> {
        let json = |n: usize| args.get(n).map_or(&Value::Null, Arg::json);
        let text = |n: usize| json(n).as_str().unwrap_or_default().to_string();
        match (actor, method) {
            ("MainThreadSecretState", _) => {
                let Some(id) = ExtensionId::parse(&text(0)) else {
                    to.reply(failed("whose secret is it?".into()));
                    return None;
                };
                self.exthost_secret(id, method, text(1), text(2), to, cx);
            }
            ("MainThreadAuthentication", "$registerAuthenticationProvider") => {
                let details = json(0);
                let part = |key: &str| details[key].as_str().unwrap_or_default().to_string();
                let on = self.exthost.on_mut()?;
                let label = part("label");
                on.accounts.all.insert(part("id"), SignIn { label });
                to.reply(Reply::Empty);
            }
            ("MainThreadAuthentication", "$unregisterAuthenticationProvider") => {
                let on = self.exthost.on_mut()?;
                on.accounts.all.remove(&text(0));
                to.reply(Reply::Empty);
            }
            ("MainThreadAuthentication", "$ensureProvider") => {
                self.exthost_wants(&format!("onAuthenticationRequest:{}", text(0)), cx);
                to.reply(Reply::Empty);
            }
            ("MainThreadAuthentication", "$sendDidChangeSessions") => {
                let on = self.exthost.on()?;
                if let Some(one) = on.accounts.all.get(&text(0)) {
                    let args = vec![json!(text(0)), json!(one.label)];
                    let method = "$onDidChangeAuthenticationSessions";
                    on.tell("ExtHostAuthentication", method, args);
                }
                to.reply(Reply::Empty);
            }
            ("MainThreadAuthentication", "$getAccounts") => {
                let on = self.exthost.on()?;
                if !on.accounts.all.contains_key(&text(0)) {
                    to.reply(Reply::Json(json!([])));
                    return None;
                }
                let args = vec![json!(text(0)), Value::Null, json!({})];
                let sessions = call(&on.host, "$getSessions", args);
                cx.background_executor()
                    .spawn(async move {
                        let sessions = sessions.await.unwrap_or_default();
                        let mut all: Vec<Value> = Vec::new();
                        for s in sessions.as_array().into_iter().flatten() {
                            if !all.contains(&s["account"]) {
                                all.push(s["account"].clone());
                            }
                        }
                        to.reply(Reply::Json(all.into()));
                    })
                    .detach();
            }
            ("MainThreadAuthentication", "$removeSession") => {
                let on = self.exthost.on()?;
                let args = vec![json!(text(0)), json!(text(1))];
                let call = call(&on.host, "$removeSession", args);
                cx.background_executor()
                    .spawn(async move { to.reply(passed(call.await)) })
                    .detach();
            }
            ("MainThreadAuthentication", "$getSession") => {
                let options = json(4);
                // `true`, or an object that says why.
                let set = |key: &str| options[key] == true || options[key].is_object();
                let wanted = Wanted {
                    provider: text(0),
                    scopes: json(1).clone(),
                    who: text(2),
                    name: text(3),
                    account: options["account"].clone(),
                    create: set("createIfNone"),
                    anew: set("forceNewSession"),
                };
                self.exthost_sign_in(wanted, to, window, cx);
            }
            _ => return Some(to),
        }
        None
    }

    fn exthost_secret(
        &mut self,
        id: ExtensionId,
        method: &str,
        key: String,
        value: String,
        to: Responder,
        cx: &mut Context<Self>,
    ) {
        let (at, names) = (address(&id, &key), self.secret_names(cx));
        let real = cx.has_global::<Keychain>();
        let there = match method {
            "$getPassword" => {
                if !real {
                    let held = self.secrets.get(&at);
                    return to.reply(held.map_or(Reply::Empty, |s| Reply::Json(json!(s))));
                }
                let read = cx.read_credentials(&at);
                cx.background_executor()
                    .spawn(async move {
                        to.reply(match read.await {
                            Ok(Some((_, secret))) => {
                                Reply::Json(json!(String::from_utf8_lossy(&secret)))
                            }
                            Ok(None) => Reply::Empty,
                            Err(why) => failed(why.to_string()),
                        });
                    })
                    .detach();
                return;
            }
            "$getKeys" => {
                let all = names.map(|n| n.secrets(&id)).unwrap_or_default();
                return to.reply(Reply::Json(json!(all)));
            }
            "$setPassword" => true,
            "$deletePassword" => false,
            _ => return,
        };
        let done = match (real, there) {
            (true, true) => cx.write_credentials(&at, &key, value.as_bytes()),
            (true, false) => cx.delete_credentials(&at),
            (false, true) => {
                self.secrets.insert(at, value);
                gpui::Task::ready(Ok(()))
            }
            (false, false) => {
                self.secrets.remove(&at);
                gpui::Task::ready(Ok(()))
            }
        };
        let host = self.exthost.on().map(|on| on.host.clone());
        cx.background_executor()
            .spawn(async move {
                // One that was not there is as good as gone.
                if let Err(why) = done.await
                    && there
                {
                    return to.reply(failed(why.to_string()));
                }
                if let Some(Err(why)) = names.map(|n| n.keep_secret(&id, &key, there)) {
                    tracing::warn!(%why, "the name of a secret was not kept");
                }
                to.reply(Reply::Empty);
                if let Some(host) = host {
                    let event = Arg::Json(json!({"extensionId": id.to_string(), "key": key}));
                    drop(host.call("ExtHostSecretState", "$onDidChangePassword", vec![event]));
                }
            })
            .detach();
    }

    /// Whether extension `who` brings the sign-in `provider` itself.
    fn brings(&self, who: &str, provider: &str, cx: &App) -> bool {
        let id = ExtensionId::parse(who);
        let all = cx.try_global::<Extensions>();
        let one = id.and_then(|id| all?.find(&id).cloned());
        let brought = one.and_then(|e| {
            let all = e.manifest.json["contributes"]["authentication"].as_array()?;
            Some(all.iter().any(|a| a["id"] == provider))
        });
        brought == Some(true)
    }

    /// Answers with a session of a provider: one there is, or a new one. An extension that did
    /// not bring the provider gets one only if the user lets it.
    fn exthost_sign_in(
        &mut self,
        wanted: Wanted,
        to: Responder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(on) = self.exthost.on() else { return };
        if !wanted.scopes.is_array() && !wanted.scopes.is_null() {
            return to.reply(failed("signing in to a challenge is not supported".into()));
        }
        let host = on.host.clone();
        let event = format!("onAuthenticationRequest:{}", wanted.provider);
        let event = vec![Arg::Json(json!(event)), Arg::Json(json!(0))];
        let known = on.accounts.all.contains_key(&wanted.provider);
        let activated =
            (!known).then(|| host.call("ExtHostExtensionService", "$activateByEvent", event));
        cx.spawn_in(window, async move |this, cx| {
            if let Some(activated) = activated {
                drop(activated.await);
            }
            let provider = wanted.provider.clone();
            let brought = wanted.who.clone();
            let found = update_workbench(&this, cx, move |wb, _, cx| {
                let on = wb.exthost.on()?;
                let label = on.accounts.all.get(&provider)?.label.clone();
                let key = (provider.clone(), brought.clone());
                let may = on.accounts.allowed.contains(&key) || wb.brings(&brought, &provider, cx);
                Some((label, may))
            });
            let Some((label, may)) = found.await.flatten() else {
                let why = format!(
                    "No authentication provider '{}' is currently registered.",
                    wanted.provider
                );
                return to.reply(failed(why));
            };
            let account = json!({"account": wanted.account});
            let args = vec![
                json!(wanted.provider),
                wanted.scopes.clone(),
                account.clone(),
            ];
            let there = match call(&host, "$getSessions", args.clone()).await {
                Ok(all) => all[0].clone(),
                Err(why) => return to.reply(passed(Err(why))),
            };
            let have = !there.is_null() && !wanted.anew;
            if !(have && may || wanted.create || wanted.anew) {
                return to.reply(Reply::Empty);
            }
            if !may {
                let account = there["account"]["label"].as_str().filter(|_| have);
                let question = question(&wanted.name, &label, account);
                let (who, provider) = (wanted.who.clone(), wanted.provider.clone());
                let asked = update_workbench(&this, cx, move |wb, window, cx| {
                    wb.show_dialog(question, window, cx)
                });
                let Some(asked) = asked.await else { return };
                if asked.await.button != Some(ALLOW) {
                    return to.reply(failed("User did not consent to login.".into()));
                }
                update_workbench(&this, cx, move |wb, _, _| {
                    if let Some(on) = wb.exthost.on_mut() {
                        on.accounts.allowed.insert((provider, who));
                    }
                })
                .await;
            }
            if have {
                return to.reply(Reply::Json(there));
            }
            let mut args = args;
            if wanted.scopes.is_null() {
                args[1] = json!([]);
            }
            to.reply(passed(call(&host, "$createSession", args).await));
        })
        .detach();
    }
}

const ALLOW: u32 = 1;

fn question(extension: &str, label: &str, account: Option<&str>) -> DialogSpec {
    let message = match account {
        Some(account) => {
            format!("The extension '{extension}' wants to access the {label} account '{account}'.")
        }
        None => format!("The extension '{extension}' wants to sign in using {label}."),
    };
    let button = |id: u32, label: &str| DialogButton {
        id,
        label: label.into(),
        sublabel: None,
    };
    DialogSpec {
        message,
        details: Vec::new(),
        icon: Some(DialogIcon::Info),
        buttons: vec![button(ALLOW, "Allow")],
        cancel: Some(button(0, "Cancel")),
        checkbox: None,
        disable_close: false,
    }
}
