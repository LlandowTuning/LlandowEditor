//! User-requested package discovery via a signed-in WebAssembly account.
//! A catalogue belongs to one sign-in and one viewport. Closing the manager,
//! changing provider or losing access also cancels its pending review.

use super::super::packages::Action;
use super::*;
use le_ext::account::{Offer, parse_download, parse_offers};
use le_ext::package::{self, Review};
use le_ext::{Found, Session};
use std::sync::Weak;

enum Answer {
    Catalogue(Vec<Offer>),
    Review(Box<Review>),
}

pub(super) struct Delivery {
    id: String,
    hash: String,
    generation: u64,
    epoch: u64,
    session: Session,
    cancel: Arc<AtomicBool>,
    pending: Option<Background<Result<Answer, String>>>,
    offers: Option<Vec<Offer>>,
    error: Option<String>,
}

impl Drop for Delivery {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

impl Delivery {
    fn provider<'a>(&self, window: &'a PluginsWindow) -> Option<&'a Found> {
        let manager = &window.manager;
        if window.locked
            || self.epoch != manager.acct.delivery_epoch
            || self.generation != manager.generation
            || window.busy(&self.id)
            || !matches!(manager.loaded.get(&self.hash), Some(Ok(_)))
        {
            return None;
        }
        let found = manager.found.iter().find(|f| f.hash == self.hash)?;
        let m = found.manifest.as_ref().ok()?;
        if m.id != self.id
            || !m.account.as_ref()?.delivery
            || !window.caps_of(m, &self.hash).contains(&Capability::Net)
            || manager.env.session(&self.id).ok().flatten().as_ref() != Some(&self.session)
            || !window.state_of(m, &self.hash).is_ready()
        {
            return None;
        }
        Some(found)
    }

    fn request(&mut self, window: &PluginsWindow, offer: Option<Offer>) -> Result<(), String> {
        let found = self.provider(window).ok_or("The account changed. Sign in again.")?;
        if self.pending.is_some() || window.package.is_some() {
            return Err("Finish the current package review first.".into());
        }
        let cancel = self.cancel.clone();
        let session = Some(&self.session);
        let rx = match offer {
            None => window.account_job(found, "packages", serde_json::json!({}), cancel, session, |answer| {
                let bytes = answer.result.ok_or("The account did not return a list.")?;
                parse_offers(&bytes).map(Answer::Catalogue)
            })?,
            Some(offer) => {
                if !self.offers.as_ref().is_some_and(|items| items.contains(&offer)) {
                    return Err("Refresh the list before downloading a plugin.".into());
                }
                let root = window.manager.folder.clone();
                let host = window.manager.host().clone();
                let args = serde_json::json!({ "id": offer.id });
                window.account_job(found, "download", args, cancel, session, move |answer| {
                    let bytes = answer.result.ok_or("The account did not return a package.")?;
                    let archive = parse_download(&bytes, &offer)?;
                    let review = package::review_bytes(&host, &root, archive)?;
                    check_offer(&review, &offer)?;
                    Ok(Answer::Review(Box::new(review)))
                })?
            }
        };
        self.pending = Some(rx);
        Ok(())
    }
}

// parse_download checked the SHA-256 of the whole archive. Review.hash hashes
// the manifest and compiled input for grants and is deliberately different.
fn check_offer(review: &Review, offer: &Offer) -> Result<(), String> {
    let m = &review.manifest;
    if m.id != offer.id || m.version != offer.version || m.name != offer.name {
        return Err("The package details do not match the listing. Refresh the list and try again.".into());
    }
    if m.connection.is_some() {
        return Err("An account cannot supply an editor-managed connection.".into());
    }
    if review.previous.is_some() {
        return Err("This plugin is already installed. Account downloads cannot replace existing plugins.".into());
    }
    Ok(())
}

impl PluginsWindow {
    pub(in crate::services::plugins) fn delivery_current(&self, ticket: &Weak<AtomicBool>) -> bool {
        self.forms.delivery.as_ref().is_some_and(|d| Weak::ptr_eq(ticket, &Arc::downgrade(&d.cancel)) && d.provider(self).is_some())
    }

    pub(super) fn poll_delivery(&mut self) {
        let Some(d) = &self.forms.delivery else { return };
        if d.provider(self).is_none() {
            self.forms.delivery = None;
            return;
        }
        let Some(d) = &mut self.forms.delivery else { return };
        let Some(rx) = &d.pending else { return };
        let Some(result) = rx.answer("The package request stopped. Please try again.") else { return };
        d.pending = None;
        match result {
            Ok(Answer::Catalogue(items)) => d.offers = Some(items),
            Ok(Answer::Review(review)) if self.package.is_none() => {
                self.package = Some(Action::Delivered(review, Arc::downgrade(&d.cancel)));
            }
            Ok(Answer::Review(_)) => d.error = Some("Finish the other package review, then try again.".into()),
            Err(reason) => d.error = Some(reason),
        }
    }

    pub(super) fn delivery_ui(&mut self, ui: &mut egui::Ui, m: &Manifest, hash: &str, session: &Session) {
        // Never fetch on sign-in, selection, opening the window or a repaint.
        let mut delivery = self.forms.delivery.take().filter(|d| d.provider(self).is_some());
        let busy = delivery.as_ref().is_some_and(|d| d.pending.is_some());
        let enabled = !busy && self.package.is_none();
        if command(ui, icon::IMPORT, "Available plugins…", false, enabled).clicked() {
            let mut d = Delivery {
                id: m.id.clone(),
                hash: hash.into(),
                generation: self.manager.generation,
                epoch: self.manager.acct.delivery_epoch,
                session: session.clone(),
                cancel: Arc::new(AtomicBool::new(false)),
                pending: None,
                offers: None,
                error: None,
            };
            d.error = d.request(self, None).err();
            delivery = Some(d);
        }
        let Some(mut d) = delivery else { return };
        if let Some(error) = &d.error {
            notice(ui, icon::WARNING, pal().warning(), error);
        }
        if d.pending.is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.label(if d.offers.is_some() { "Checking the download…" } else { "Fetching the list…" });
                if ui.small_button("Cancel").clicked() {
                    d.cancel.store(true, Ordering::SeqCst);
                }
            });
            if d.cancel.load(Ordering::SeqCst) {
                return;
            }
        }
        let mut selected = None;
        if let Some(offers) = &d.offers {
            if offers.is_empty() {
                ui.label("No plugins are available for this account.");
            } else {
                ui.label(RichText::new("Review downloads before installing.").color(pal().muted));
            }
            for offer in offers {
                ui.separator();
                ui.add(egui::Label::new(RichText::new(&offer.name).strong()).wrap());
                ui.add(egui::Label::new(RichText::new(format!("{}  ·  {}", offer.id, offer.version)).small().color(pal().muted)).wrap());
                if self.manager.found.iter().any(|f| f.id().eq_ignore_ascii_case(&offer.id)) {
                    ui.label(RichText::new("Already installed").color(pal().muted));
                } else if command(ui, icon::IMPORT, "Review…", false, enabled)
                    .on_hover_text(format!("Download {} for review", offer.name))
                    .clicked()
                {
                    selected = Some(offer.clone());
                }
            }
            ui.separator();
        }
        if selected.is_some() {
            d.error = d.request(self, selected).err();
        }
        self.forms.delivery = Some(d);
    }
}

#[cfg(test)]
mod tests;
