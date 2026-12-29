//! Store → Streaming services.
//!
//! Every service has a page with its ways to watch: what each one is, how
//! well it works here, and the buttons to get and open it. A way the service
//! rules out shows the reason and has no button.
//!
//! Which services there are and what is known about them is data
//! ([`crate::providers`]); no service is known by name here. What a way
//! needs is looked up in the [`ShellContext`], so a page is always about
//! this TV: [`cards`] gives everything there is to show.

use super::*;
use crate::apps::AppSource;
use crate::providers::record::{self, Test};
use crate::providers::website::Added;
use crate::providers::{PROVIDERS, Provider, Route, Status, Way};

/// What [`Overlay::Service`] shows of a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceView {
    /// Its ways to watch.
    Page,
    /// "Allow protected video?", before its website is added: Cancel (0, the
    /// default) or Allow (1).
    Consent,
    /// "Remove Netflix?": Cancel (0, the default) or Remove (1).
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceEffect {
    /// Put the website among the apps.
    AddWebsite(Added),
    /// Take it away again, with everything Firefox keeps for it.
    RemoveWebsite(&'static str),
    /// Show Google Play's page of this app.
    GooglePlay(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceButton {
    /// Open the app (an index into `ctx.apps`).
    Open(usize),
    OpenCatos(CatosApp),
    /// CatosTV's own app isn't there yet: its page in the Store.
    Details(CatosApp),
    /// Add the website to the apps.
    Add,
    Remove,
    /// Google Play's page of the app.
    GooglePlay,
    /// Settings → Android.
    SetUpAndroid,
}

impl ServiceButton {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open(_) | Self::OpenCatos(_) => "Open",
            Self::Details(_) => "Details",
            Self::Add => "Add",
            Self::Remove => "Remove",
            Self::GooglePlay => "Google Play",
            Self::SetUpAndroid => "Set up Android",
        }
    }

    /// The one that leads to watching, not the one beside it.
    pub fn primary(self) -> bool {
        self != Self::Remove
    }
}

/// One way to watch, on this TV.
#[derive(Debug, Clone)]
pub struct Card<'a> {
    pub route: &'static Route,
    pub status: Status,
    /// The test that says so.
    pub test: Option<&'a Test>,
    /// What this TV still needs, if a button alone doesn't do it.
    pub hint: Option<&'static str>,
    pub buttons: Vec<ServiceButton>,
}

/// The ways to `service`, without those whose app is hidden: hidden apps
/// show nowhere but behind their PIN.
pub fn cards<'a>(service: &'static Provider, ctx: &ShellContext<'a>) -> Vec<Card<'a>> {
    service
        .routes
        .iter()
        .filter(|r| !is_hidden(service, r.way, ctx))
        .map(|route| {
            let test = record::latest(&ctx.sys.service_tests, service.id, route.way);
            let (hint, buttons) = match route.blocked {
                Some(_) => (None, vec![]),
                None => on_this_tv(service, route.way, ctx),
            };
            Card {
                route,
                status: route.status(test),
                test,
                hint,
                buttons,
            }
        })
        .collect()
}

/// The services the Store lists.
pub fn listed(ctx: &ShellContext) -> Vec<&'static Provider> {
    PROVIDERS
        .iter()
        .filter(|p| !cards(p, ctx).is_empty())
        .collect()
}

/// The best any way does that shows.
pub fn status(service: &'static Provider, ctx: &ShellContext) -> Status {
    let all = cards(service, ctx).into_iter().map(|c| c.status);
    all.max().unwrap_or(Status::Untested)
}

/// Every button of the page, in the order the focus takes, with the place of
/// its card.
pub fn buttons(service: &'static Provider, ctx: &ShellContext) -> Vec<(usize, ServiceButton)> {
    cards(service, ctx)
        .into_iter()
        .enumerate()
        .flat_map(|(i, card)| card.buttons.into_iter().map(move |b| (i, b)))
        .collect()
}

/// Is one of its apps there already?
pub fn is_there(service: &'static Provider, ctx: &ShellContext) -> bool {
    buttons(service, ctx)
        .iter()
        .any(|(_, b)| matches!(b, ServiceButton::Open(_) | ServiceButton::OpenCatos(_)))
}

fn is_app(service: &Provider, way: Way, app: &crate::apps::AppEntry) -> bool {
    match (way, &app.source) {
        (Way::Catos(own), _) => own.matches_entry(app),
        (Way::AndroidTv { package }, AppSource::Android { package: p }) => p == package,
        (Way::Website { .. }, AppSource::Website { service: id }) => id == service.id,
        _ => false,
    }
}

fn is_hidden(service: &Provider, way: Way, ctx: &ShellContext) -> bool {
    match way {
        Way::Catos(app) => !catos_visible(app, ctx),
        _ => {
            let hidden = &ctx.sys.hidden_apps;
            hidden.iter().any(|a| is_app(service, way, &a.entry))
        }
    }
}

/// What a way that isn't blocked needs here: a word about it, and buttons.
fn on_this_tv(
    service: &Provider,
    way: Way,
    ctx: &ShellContext,
) -> (Option<&'static str>, Vec<ServiceButton>) {
    use ServiceButton as B;
    let app = ctx
        .apps
        .iter()
        .position(|a| a.installed && is_app(service, way, &a.entry));
    match way {
        Way::Catos(own) if app.is_some() => (None, vec![B::OpenCatos(own)]),
        Way::Catos(own) => (None, vec![B::Details(own)]),
        Way::Website { .. } => match (app, ctx.prefs.website(service.id)) {
            (Some(i), _) => (None, vec![B::Open(i), B::Remove]),
            (None, Some(_)) => (Some("Firefox isn't installed on this TV"), vec![B::Remove]),
            (None, None) => (None, vec![B::Add]),
        },
        Way::AndroidTv { .. } => match (app, ctx.sys.android_image.as_deref()) {
            (Some(i), _) => (None, vec![B::Open(i)]),
            _ if !ctx.sys.android.installed => {
                (Some("Android apps aren't available on this TV"), vec![])
            }
            (None, Some(image)) if ctx.sys.android.initialized => {
                if image.ends_with("-gapps") {
                    let hint = "Google Play needs this TV registered: Settings → Android";
                    (Some(hint), vec![B::GooglePlay])
                } else {
                    (Some("Android was set up without Google Play"), vec![])
                }
            }
            _ => (Some("Android is not set up yet"), vec![B::SetUpAndroid]),
        },
    }
}

/// The button a key leads to: Left and Right within a card, Up and Down from
/// card to card, keeping the place in the row.
fn step_button(buttons: &[(usize, ServiceButton)], at: usize, action: Action) -> usize {
    let Some(&(card, _)) = buttons.get(at) else {
        return 0;
    };
    let first = |c: usize| buttons.iter().position(|(k, _)| *k == c).unwrap_or(at);
    let count = |c: usize| buttons.iter().filter(|(k, _)| *k == c).count();
    let next = match action {
        Action::Left => return at.saturating_sub(1).max(first(card)),
        Action::Right => return (at + 1).min(first(card) + count(card) - 1),
        Action::Up => buttons.iter().rev().map(|b| b.0).find(|k| *k < card),
        Action::Down => buttons.iter().map(|b| b.0).find(|k| *k > card),
        _ => None,
    };
    next.map_or(at, |c| {
        first(c) + (at - first(card)).min(count(c).saturating_sub(1))
    })
}

impl StoreItem {
    pub(super) fn from_service(service: &Provider) -> Self {
        Self {
            id: service.item_id(),
            name: service.name.into(),
            blurb: service.blurb.into(),
        }
    }
}

impl Shell {
    pub(super) fn open_service(&mut self, service: &'static Provider, view: ServiceView) {
        self.overlays.push(Overlay::Service {
            service,
            view,
            index: 0,
        });
    }

    pub(super) fn service_len(
        &self,
        service: &'static Provider,
        view: ServiceView,
        ctx: &ShellContext,
    ) -> usize {
        match view {
            ServiceView::Page => buttons(service, ctx).len(),
            ServiceView::Consent | ServiceView::Remove => 2,
        }
    }

    pub(super) fn handle_service(&mut self, action: Action, ctx: &ShellContext) -> Vec<Effect> {
        let Some(Overlay::Service {
            service,
            view,
            index,
        }) = self.overlays.last_mut()
        else {
            return vec![];
        };
        let (service, view) = (*service, *view);
        let is_ok = matches!(action, Action::Ok | Action::OkLong);
        if action == Action::Back {
            self.overlays.pop();
            return vec![];
        }
        if view == ServiceView::Page {
            let all = buttons(service, ctx);
            return match all.get(*index) {
                Some((_, button)) if is_ok => self.press_service(service, *button, ctx),
                _ => {
                    *index = step_button(&all, *index, action);
                    vec![]
                }
            };
        }
        match action {
            Action::Left | Action::Up => *index = 0,
            Action::Right | Action::Down => *index = 1,
            _ if is_ok => {
                let yes = *index == 1;
                self.overlays.pop();
                if yes {
                    return vec![Effect::Service(match view {
                        ServiceView::Remove => ServiceEffect::RemoveWebsite(service.id),
                        _ => add(service, true),
                    })];
                }
            }
            _ => {}
        }
        vec![]
    }

    fn press_service(
        &mut self,
        service: &'static Provider,
        button: ServiceButton,
        ctx: &ShellContext,
    ) -> Vec<Effect> {
        match button {
            ServiceButton::Open(app) => {
                self.overlays.pop();
                self.activate_app(app, ctx)
            }
            ServiceButton::OpenCatos(app) => {
                self.overlays.pop();
                vec![Effect::OpenCatosApp(app)]
            }
            ServiceButton::Details(app) => self.open_store_app(StoreItem::from_catos_app(app)),
            ServiceButton::Add => {
                let needs_widevine = service
                    .website()
                    .is_some_and(|r| matches!(r.way, Way::Website { widevine: true, .. }));
                if needs_widevine {
                    self.open_service(service, ServiceView::Consent);
                    return vec![];
                }
                vec![Effect::Service(add(service, false))]
            }
            ServiceButton::Remove => {
                self.open_service(service, ServiceView::Remove);
                vec![]
            }
            ServiceButton::GooglePlay => service
                .routes
                .iter()
                .find_map(|r| match r.way {
                    Way::AndroidTv { package } => Some(package),
                    _ => None,
                })
                .map(|package| Effect::Service(ServiceEffect::GooglePlay(package)))
                .into_iter()
                .collect(),
            ServiceButton::SetUpAndroid => {
                self.show_setting(Category::Android, RowId::AndroidSetup, ctx);
                vec![]
            }
        }
    }

    /// The service whose website `app` (an index into `ctx.apps`) is.
    pub(super) fn website_service(app: usize, ctx: &ShellContext) -> Option<&'static Provider> {
        match &ctx.apps.get(app)?.entry.source {
            AppSource::Website { service } => crate::providers::by_id(service),
            _ => None,
        }
    }
}

fn add(service: &Provider, widevine: bool) -> ServiceEffect {
    ServiceEffect::AddWebsite(Added {
        id: service.id.into(),
        widevine,
    })
}
