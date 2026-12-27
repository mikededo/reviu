use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::domain::review::{
    Comment, FeedbackThread, SentComment, WorkspaceReview, sent_comment_id,
};
use crate::domain::workspace::{CommitId, Repo, Workspace, WorkspaceKind};
use crate::ports::{PortError, Snapshot, ThreadCandidates, ThreadInfo};

use super::{
    AppState, Effect, Msg, Ports, ReviewEdit, Route, WorkspaceEntry, WorkspaceIdentity,
    record_review_edit,
};

const WAITING: &str = "El hilo espera una respuesta tuya. Contéstale antes de enviar: tu mensaje contaría como la respuesta.";
const ANSWERED: &str = "Tu mensaje ha llegado como respuesta a una pregunta del hilo. Míralo antes de volver a enviarlo.";
const UNKNOWN: &str = "No sabemos si ha llegado. Míralo en el hilo antes de volver a enviarlo.";
const UNKNOWN_WITHOUT_LINK: &str =
    "No sabemos si ha llegado. Si lo reenvías, el mensaje podría llegar dos veces.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Existing(String),
    New,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryTarget {
    Existing(ThreadInfo),
    New(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryFailure {
    AwaitingUser,
    Answered,
    Unknown,
    Failed(String),
}

impl From<PortError> for DeliveryFailure {
    fn from(error: PortError) -> Self {
        match error {
            PortError::ThreadAwaitingUser => Self::AwaitingUser,
            PortError::ThreadAnswered => Self::Answered,
            PortError::ThreadDeliveryUnknown => Self::Unknown,
            other => Self::Failed(error_text(other)),
        }
    }
}

pub(super) fn error_text(error: PortError) -> String {
    match error {
        PortError::InvalidData(text) => text,
        other => other.to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedbackMsg {
    Toggle,
    Open,
    Close,
    RetryCandidates(u64),
    Choose {
        ticket: u64,
        choice: Choice,
    },
    Send(u64),
    ThreadOpened {
        ticket: u64,
        url: String,
    },
    CandidatesLoaded {
        request: u64,
        handoff: Option<String>,
        result: Result<ThreadCandidates, String>,
    },
    HandoffRecorded(PathBuf),
    Delivered {
        request: u64,
        result: Result<ThreadInfo, DeliveryFailure>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedbackEffect {
    Candidates {
        request: u64,
        repo: Repo,
        workspace_path: PathBuf,
        kind: WorkspaceKind,
    },
    Send {
        request: u64,
        repo: Repo,
        target: DeliveryTarget,
        message: String,
    },
}

pub(super) fn run(ports: &Ports, effect: FeedbackEffect) -> Msg {
    let threads = ports.threads.as_ref();
    let result = match effect {
        FeedbackEffect::Candidates {
            request,
            repo,
            workspace_path,
            kind,
        } => {
            let handoff = match kind {
                WorkspaceKind::Checkout => ports
                    .reviews
                    .handoff_thread(&repo, &workspace_path)
                    .unwrap_or_default(),
                WorkspaceKind::Bookmark => None,
            };
            let result = threads
                .feedback_candidates(&repo, &workspace_path)
                .map(|mut candidates| {
                    if kind == WorkspaceKind::Bookmark {
                        for thread in &mut candidates.available {
                            thread.here = false;
                        }
                        candidates
                            .available
                            .sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
                    }
                    candidates
                })
                .map_err(error_text);
            FeedbackMsg::CandidatesLoaded {
                request,
                handoff,
                result,
            }
        }
        FeedbackEffect::Send {
            request,
            repo,
            target,
            message,
        } => {
            let result = match target {
                DeliveryTarget::Existing(mut thread) => {
                    threads.send(&thread.id, &message).map(|()| {
                        thread.awaiting_user = false;
                        thread
                    })
                }
                DeliveryTarget::New(title) => threads.start(&repo, &title, &message),
            };
            FeedbackMsg::Delivered {
                request,
                result: result.map_err(DeliveryFailure::from),
            }
        }
    };
    Msg::Feedback(result)
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Feedback {
    next_id: u64,
    version: u64,
    open: Option<WorkspaceIdentity>,
    sessions: BTreeMap<WorkspaceIdentity, Session>,
    deliveries: BTreeMap<u64, Delivery>,
    /// The window closes once nothing is being sent; whether unsaved text goes with it.
    close_after_delivery: Option<bool>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Session {
    ticket: u64,
    pending: bool,
    loading: bool,
    lookup_error: Option<String>,
    candidates: Vec<ThreadInfo>,
    handoff: Option<String>,
    manual: Option<Choice>,
    unlisted_start: Option<ThreadInfo>,
    failure: Option<Failure>,
    waiting: Option<(String, u64)>,
    sent: Option<FeedbackThread>,
    sent_drafts: BTreeMap<String, Comment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Failure {
    reason: DeliveryFailure,
    target: DeliveryTarget,
    thread_opened: bool,
}

impl Failure {
    fn thread_url(&self) -> Option<&str> {
        match &self.target {
            DeliveryTarget::Existing(thread) => web_link(&thread.url),
            DeliveryTarget::New(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Delivery {
    checkout: WorkspaceIdentity,
    review: SubmittedReview,
    head: CommitId,
    target: DeliveryTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SubmittedReview {
    drafts: Vec<Comment>,
    note: Option<String>,
}

impl SubmittedReview {
    fn capture(review: &WorkspaceReview) -> Self {
        Self {
            drafts: review.drafts.clone(),
            note: (!review.note.trim().is_empty()).then(|| review.note.clone()),
        }
    }

    fn contains_draft(&self, draft: &Comment) -> bool {
        self.drafts.iter().any(|sent| sent == draft)
    }

    fn clear_delivered(&self, review: &mut WorkspaceReview) {
        review.drafts.retain(|draft| !self.contains_draft(draft));
        if self.note.as_ref() == Some(&review.note) {
            review.note.clear();
        }
    }

    fn move_delivered(&self, review: &mut WorkspaceReview, head: &CommitId, thread: &str) {
        for comment in &self.drafts {
            let id = sent_comment_id(&comment.id, &comment.target, &comment.body, head);
            if review
                .sent_comments
                .iter()
                .any(|existing| existing.id == id)
            {
                continue;
            }
            review.sent_comments.push(SentComment {
                id,
                comment: comment.clone(),
                head: head.clone(),
                thread: thread.to_owned(),
            });
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SentEdit {
    kind: WorkspaceKind,
    head: CommitId,
    thread: FeedbackThread,
    review: SubmittedReview,
}

impl SentEdit {
    pub(super) fn applies_to(&self, workspace: &Workspace) -> bool {
        self.kind == workspace.kind && self.thread.workspace_path == workspace.path
    }

    pub(super) fn apply(&self, review: &mut WorkspaceReview) {
        self.review.clear_delivered(review);
        self.review
            .move_delivered(review, &self.head, &self.thread.id);
        review.mark_feedback_sent(&self.head, &self.thread);
    }
}

impl Feedback {
    fn fresh_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    pub(super) fn changed(&mut self) {
        self.version += 1;
    }

    pub(super) fn take_sent_draft(
        &mut self,
        repo: &Repo,
        workspace: &Workspace,
        id: &str,
        body: &str,
    ) -> Option<Comment> {
        let session = self
            .sessions
            .get_mut(&WorkspaceIdentity::new(&repo.root, workspace))?;
        let draft = session.sent_drafts.get(id)?;
        if draft.body == body {
            return None;
        }
        let draft = session.sent_drafts.remove(id);
        self.changed();
        draft
    }

    fn sending(&self, checkout: &WorkspaceIdentity) -> bool {
        self.deliveries.values().any(|send| {
            let pending = &send.checkout;
            pending.kind == checkout.kind
                && pending.root == checkout.root
                && pending.path == checkout.path
                && (checkout.kind == WorkspaceKind::Checkout || pending.name == checkout.name)
        })
    }
}

impl AppState {
    pub fn feedback_version(&self) -> u64 {
        self.feedback.version
    }

    pub fn defer_close_for_feedback(&mut self, discard_text: bool) -> bool {
        let sending = !self.feedback.deliveries.is_empty();
        if sending && self.feedback.close_after_delivery != Some(discard_text) {
            self.feedback.close_after_delivery = Some(discard_text);
            self.feedback.changed();
        }
        sending
    }

    pub fn ready_to_close_after_feedback(&self) -> bool {
        self.feedback.close_after_delivery.is_some()
            && self.feedback.deliveries.is_empty()
            && !self.has_deferred_deliveries()
    }

    /// Returns whether the close was going to discard unsaved text.
    pub fn cancel_close_after_feedback(&mut self) -> bool {
        let Some(discard_text) = self.feedback.close_after_delivery.take() else {
            return false;
        };
        self.feedback.changed();
        discard_text
    }

    pub(in crate::app) fn feedback_close_notice(&self) -> Option<&'static str> {
        (self.feedback.close_after_delivery.is_some() && !self.feedback.deliveries.is_empty())
            .then_some("Enviando feedback… Reviu se cerrará al terminar.")
    }

    pub fn protects_feedback(&self, root: &Path, workspace: &str) -> bool {
        self.feedback
            .deliveries
            .values()
            .any(|send| send.checkout.root == root && send.checkout.name == workspace)
    }
}

fn active(state: &AppState) -> Option<(&Repo, &WorkspaceEntry)> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    let entry = state
        .workspaces
        .iter()
        .find(|entry| &entry.workspace.name == name)?;
    Some((state.repo.ready()?, entry))
}

fn active_checkout(state: &AppState) -> Option<WorkspaceIdentity> {
    let (repo, entry) = active(state)?;
    Some(WorkspaceIdentity::new(&repo.root, &entry.workspace))
}

pub(super) fn sync_checkout(state: &mut AppState, effects: &mut Vec<Effect>) {
    if let Some(open) = &state.feedback.open
        && active_checkout(state).as_ref() != Some(open)
    {
        effects.extend(open_panel(state));
    }
    if effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::LoadDiff {
                snapshot: Snapshot::Refresh,
                ..
            }
        )
    }) {
        effects.extend(prefetch(state));
    }
}

fn close_panel(state: &mut AppState) -> Vec<Effect> {
    if state.feedback.open.take().is_some() {
        state.feedback.changed();
    }
    Vec::new()
}

pub(super) fn show_panel(state: &mut AppState) -> Vec<Effect> {
    if state.feedback.open.is_some() {
        return Vec::new();
    }
    open_panel(state)
}

fn open_panel(state: &mut AppState) -> Vec<Effect> {
    let Some((repo, entry)) = active(state) else {
        return close_panel(state);
    };
    let checkout = WorkspaceIdentity::new(&repo.root, &entry.workspace);
    let repo = repo.clone();
    let path = checkout.path.clone();
    let showing = state.feedback.open.as_ref() == Some(&checkout);
    let (pending, has_candidates) = {
        let session = state.feedback.sessions.entry(checkout.clone()).or_default();
        (session.pending, !session.candidates.is_empty())
    };
    // The panel was closed while a prefetch was already reading this checkout.
    // Opening it shows that read. An explicit reopen supersedes the one in flight.
    if pending && !showing {
        if let Some(session) = state.feedback.sessions.get_mut(&checkout) {
            session.loading = !has_candidates;
        }
        state.feedback.open = Some(checkout);
        state.feedback.changed();
        return Vec::new();
    }
    let request = state.feedback.fresh_id();
    if let Some(session) = state.feedback.sessions.get_mut(&checkout) {
        session.ticket = request;
        session.pending = true;
        // Keep the previous list up. The spinner is only for an empty panel.
        session.loading = !has_candidates;
        session.lookup_error = None;
    }
    let kind = checkout.kind;
    state.feedback.open = Some(checkout);
    state.feedback.changed();
    vec![Effect::Feedback(FeedbackEffect::Candidates {
        request,
        repo,
        workspace_path: path,
        kind,
    })]
}

fn prefetch(state: &mut AppState) -> Option<Effect> {
    let (repo, workspace) = {
        let (repo, entry) = active(state)?;
        (repo.clone(), entry.workspace.clone())
    };
    let checkout = WorkspaceIdentity::new(&repo.root, &workspace);
    let path = checkout.path.clone();
    let busy = state
        .feedback
        .sessions
        .get(&checkout)
        .is_some_and(|session| session.pending || !session.candidates.is_empty());
    if busy {
        return None;
    }
    let request = state.feedback.fresh_id();
    let kind = checkout.kind;
    let session = state.feedback.sessions.entry(checkout).or_default();
    session.ticket = request;
    session.pending = true;
    session.loading = true;
    state.feedback.changed();
    Some(Effect::Feedback(FeedbackEffect::Candidates {
        request,
        repo,
        workspace_path: path,
        kind,
    }))
}

fn candidates_loaded(
    state: &mut AppState,
    request: u64,
    handoff: Option<String>,
    result: Result<ThreadCandidates, String>,
) {
    let Some(session) = state
        .feedback
        .sessions
        .values_mut()
        .find(|session| session.ticket == request && session.pending)
    else {
        return;
    };
    session.pending = false;
    session.loading = false;
    session.handoff = handoff;
    match result {
        Ok(ThreadCandidates {
            available: mut candidates,
            settled,
        }) => {
            if let Some(thread) = session.unlisted_start.take()
                && !settled.contains(&thread.id)
                && !candidates.iter().any(|listed| listed.id == thread.id)
            {
                candidates.insert(0, thread.clone());
                session.unlisted_start = Some(thread);
            }
            if let Some((id, cutoff)) = &session.waiting {
                if request <= *cutoff {
                    if let Some(thread) = candidates.iter_mut().find(|thread| &thread.id == id) {
                        thread.awaiting_user = true;
                    }
                } else {
                    session.waiting = None;
                }
            }
            if let Some(Choice::Existing(id)) = &session.manual
                && !candidates.iter().any(|thread| &thread.id == id)
            {
                session.manual = None;
            }
            session.candidates = candidates;
        }
        Err(error) => session.lookup_error = Some(error),
    }
    state.feedback.changed();
}

fn available(session: &Session) -> &[ThreadInfo] {
    if session.loading || session.lookup_error.is_some() {
        &[]
    } else {
        &session.candidates
    }
}

fn selected_thread<'a>(session: &'a Session, entry: &WorkspaceEntry) -> Option<&'a ThreadInfo> {
    let candidates = available(session);
    if let Some(choice) = &session.manual {
        return match choice {
            Choice::Existing(id) => candidates.iter().find(|thread| &thread.id == id),
            Choice::New => None,
        };
    }
    let previous = entry
        .review
        .feedback_thread
        .as_ref()
        .filter(|thread| thread.workspace_path == entry.workspace.path)
        .map(|thread| thread.id.as_str());
    [session.handoff.as_deref(), previous]
        .into_iter()
        .flatten()
        .find_map(|id| candidates.iter().find(|thread| thread.id == id))
        .or_else(|| {
            let mut here = candidates.iter().filter(|thread| thread.here);
            let only = here.next()?;
            here.next().is_none().then_some(only)
        })
}

fn open_session(state: &AppState) -> Option<(&Session, &WorkspaceEntry, &WorkspaceIdentity)> {
    let (repo, entry) = active(state)?;
    let checkout = state
        .feedback
        .open
        .as_ref()
        .filter(|key| key.root == repo.root && key.matches(&entry.workspace))?;
    Some((state.feedback.sessions.get(checkout)?, entry, checkout))
}

fn valid_ticket(state: &AppState, ticket: u64) -> bool {
    open_session(state).is_some_and(|(session, _, _)| session.ticket == ticket)
}

pub(super) fn update(state: &mut AppState, msg: FeedbackMsg) -> Vec<Effect> {
    match msg {
        FeedbackMsg::Toggle if open_session(state).is_some() => close_panel(state),
        FeedbackMsg::Toggle | FeedbackMsg::Open => open_panel(state),
        FeedbackMsg::Close => close_panel(state),
        FeedbackMsg::RetryCandidates(ticket) if valid_ticket(state, ticket) => open_panel(state),
        FeedbackMsg::RetryCandidates(_) => Vec::new(),
        FeedbackMsg::Choose { ticket, choice } => {
            choose(state, ticket, choice);
            Vec::new()
        }
        FeedbackMsg::Send(ticket) => send(state, ticket),
        FeedbackMsg::ThreadOpened { ticket, url } => {
            thread_opened(state, ticket, &url);
            Vec::new()
        }
        FeedbackMsg::CandidatesLoaded {
            request,
            handoff,
            result,
        } => {
            candidates_loaded(state, request, handoff, result);
            Vec::new()
        }
        FeedbackMsg::HandoffRecorded(root) => {
            if open_session(state).is_some_and(|(_, _, checkout)| {
                checkout.root == root && checkout.kind == WorkspaceKind::Checkout
            }) {
                open_panel(state)
            } else {
                Vec::new()
            }
        }
        FeedbackMsg::Delivered { request, result } => {
            delivered(state, request, result).unwrap_or_default()
        }
    }
}

fn choose(state: &mut AppState, ticket: u64, choice: Choice) {
    let Some((session, _, checkout)) = open_session(state) else {
        return;
    };
    if ticket != session.ticket || state.feedback.sending(checkout) {
        return;
    }
    if let Choice::Existing(id) = &choice
        && !available(session).iter().any(|thread| &thread.id == id)
    {
        return;
    }
    let checkout = checkout.clone();
    if let Some(session) = state.feedback.sessions.get_mut(&checkout) {
        if session.manual.as_ref() != Some(&choice) {
            session.unlisted_start = None;
        }
        session.manual = Some(choice);
        if session
            .failure
            .as_ref()
            .is_some_and(|failure| matches!(failure.reason, DeliveryFailure::Failed(_)))
        {
            session.failure = None;
        }
        state.feedback.changed();
    }
}

fn displayed_head(state: &AppState, checkout: &WorkspaceIdentity) -> Option<CommitId> {
    let open = state
        .open
        .as_ref()
        .filter(|open| open.name == checkout.name)?;
    Some(open.diff.ready()?.range.head.clone())
}

fn thread_opened(state: &mut AppState, ticket: u64, url: &str) {
    let Some((session, _, checkout)) = open_session(state) else {
        return;
    };
    if ticket != session.ticket {
        return;
    }
    let Some(failure) = state
        .feedback
        .sessions
        .get_mut(&checkout.clone())
        .and_then(|session| session.failure.as_mut())
    else {
        return;
    };
    if failure.reason == DeliveryFailure::Unknown
        && !failure.thread_opened
        && failure.thread_url() == Some(url)
    {
        failure.thread_opened = true;
        state.feedback.changed();
    }
}

fn send_blocker(
    state: &AppState,
    session: &Session,
    entry: &WorkspaceEntry,
    checkout: &WorkspaceIdentity,
    head: Option<&CommitId>,
    selected: Option<&ThreadInfo>,
) -> Option<&'static str> {
    if entry.review_error.is_some() {
        return Some("No se puede leer la revisión");
    }
    if state.feedback.sending(checkout) {
        return Some("Enviando…");
    }
    if state.feedback.close_after_delivery.is_some() {
        return Some("La ventana se está cerrando");
    }
    if head.is_none() {
        return Some("Espera a que se cargue la revisión");
    }
    if session.failure.as_ref().is_some_and(|failure| {
        failure.reason == DeliveryFailure::Unknown
            && !failure.thread_opened
            && failure.thread_url().is_some()
    }) {
        return Some(UNKNOWN);
    }
    if selected.is_none() && session.manual != Some(Choice::New) {
        return Some(if session.loading {
            "Espera a que termine la búsqueda de hilos"
        } else {
            "Elige un hilo"
        });
    }
    if entry.review.drafts.is_empty() && entry.review.note.trim().is_empty() {
        return Some("Escribe un comentario o una nota");
    }
    None
}

fn send(state: &mut AppState, ticket: u64) -> Vec<Effect> {
    let Some((session, entry, checkout)) = open_session(state) else {
        return Vec::new();
    };
    let selected = selected_thread(session, entry);
    let head = displayed_head(state, checkout);
    if ticket != session.ticket
        || send_blocker(state, session, entry, checkout, head.as_ref(), selected).is_some()
    {
        return Vec::new();
    }
    let Some(head) = head else {
        return Vec::new();
    };
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let target = if session.manual == Some(Choice::New) {
        DeliveryTarget::New(format!("Feedback de {}", checkout.name))
    } else if let Some(thread) = selected {
        DeliveryTarget::Existing(thread.clone())
    } else {
        return Vec::new();
    };
    let message = crate::app::view::thread_message(state, &head);
    if message.is_empty() {
        return Vec::new();
    }
    let review = SubmittedReview::capture(&entry.review);
    let checkout = checkout.clone();
    let request = state.feedback.fresh_id();
    state.feedback.deliveries.insert(
        request,
        Delivery {
            checkout: checkout.clone(),
            review,
            head,
            target: target.clone(),
        },
    );
    if let Some(session) = state.feedback.sessions.get_mut(&checkout) {
        session.failure = None;
        session.sent = None;
    }
    state.feedback.changed();
    vec![Effect::Feedback(FeedbackEffect::Send {
        request,
        repo,
        target,
        message,
    })]
}

fn delivered(
    state: &mut AppState,
    request: u64,
    result: Result<ThreadInfo, DeliveryFailure>,
) -> Option<Vec<Effect>> {
    let Delivery {
        checkout,
        review,
        head,
        target,
    } = state.feedback.deliveries.remove(&request)?;
    if result.is_ok() {
        super::comment_editors::discard_delivered(state, &checkout, |draft| {
            review.contains_draft(draft)
        });
    }
    state.feedback.changed();
    // The panel says why it failed, so the answered question makes way for it.
    if result.is_err() && state.cancel_close_after_feedback() {
        state.asks_before_closing = false;
    }
    let repo = state
        .repo
        .ready()
        .filter(|repo| repo.root == checkout.root)?
        .clone();
    let entry = state
        .workspaces
        .iter_mut()
        .find(|entry| checkout.matches(&entry.workspace))?;
    let session = state.feedback.sessions.get_mut(&checkout)?;
    let thread = match result {
        Ok(thread) => thread,
        Err(reason) => {
            if reason == DeliveryFailure::AwaitingUser
                && let DeliveryTarget::Existing(thread) = &target
            {
                session.waiting = Some((thread.id.clone(), state.feedback.next_id));
                if let Some(listed) = session
                    .candidates
                    .iter_mut()
                    .find(|listed| listed.id == thread.id)
                {
                    listed.awaiting_user = true;
                }
            }
            session.failure = Some(Failure {
                reason,
                target,
                thread_opened: false,
            });
            return None;
        }
    };
    let started = matches!(target, DeliveryTarget::New(_));
    session.waiting = None;
    if let Some(listed) = session
        .candidates
        .iter_mut()
        .find(|listed| listed.id == thread.id)
    {
        *listed = thread.clone();
    } else if started {
        session.candidates.insert(0, thread.clone());
    }
    if started {
        session.manual = Some(Choice::Existing(thread.id.clone()));
        session.unlisted_start = Some(thread.clone());
    }
    let title = thread_title(&thread.title).to_owned();
    let receipt = FeedbackThread {
        id: thread.id,
        title,
        url: thread.url,
        workspace_path: checkout.path.clone(),
    };
    session.sent = Some(receipt.clone());
    // An editor can still hold unsaved text for one of the drafts we clear.
    session.sent_drafts.extend(
        entry
            .review
            .drafts
            .iter()
            .filter(|draft| review.contains_draft(draft))
            .map(|draft| (draft.id.clone(), draft.clone())),
    );
    let edit = SentEdit {
        kind: checkout.kind,
        head,
        thread: receipt,
        review,
    };
    if entry.review_error.is_some() {
        state.defer_delivery(checkout, super::DeferredDelivery::Feedback(Box::new(edit)));
        return Some(Vec::new());
    }
    edit.apply(&mut entry.review);
    let review = entry.review.clone();
    super::rebuild_draft_rows(
        state,
        &checkout.name,
        edit.review.drafts.iter().map(|d| &d.target),
    );
    record_review_edit(
        state,
        &checkout.name,
        ReviewEdit::FeedbackSent(Box::new(edit)),
    );
    // A list already in flight can omit the thread we just started.
    let stale_list = started
        && open_session(state)
            .is_some_and(|(session, _, open)| *open == checkout && session.pending);
    let mut effects = vec![Effect::SaveReview {
        repo,
        workspace: checkout.name.clone(),
        review,
    }];
    if stale_list {
        effects.extend(open_panel(state));
        // Hide the old list until the replacement arrives, so a send cannot follow it.
        if let Some(session) = state.feedback.sessions.get_mut(&checkout) {
            session.loading = true;
        }
    }
    Some(effects)
}

pub(crate) fn new_thread_path(state: &AppState) -> Option<&Path> {
    let checkout = active_checkout(state)?;
    let (checkout, session) = state.feedback.sessions.get_key_value(&checkout)?;
    (session.manual == Some(Choice::New)).then_some(checkout.path.as_path())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadChoiceView {
    pub id: Option<String>,
    pub label: String,
    pub status: &'static str,
    pub waiting: bool,
    pub selected: bool,
}

fn thread_title(title: &str) -> &str {
    if title.trim().is_empty() {
        "Hilo sin título"
    } else {
        title
    }
}

fn choice_view(thread: &ThreadInfo, selected: bool) -> ThreadChoiceView {
    ThreadChoiceView {
        id: Some(thread.id.clone()),
        label: thread_title(&thread.title).to_owned(),
        status: if thread.awaiting_user {
            "te espera"
        } else if thread.working {
            "trabajando"
        } else {
            ""
        },
        waiting: thread.awaiting_user,
        selected,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedbackNotice {
    pub text: String,
    pub url: Option<String>,
    pub warning: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedbackPanel {
    pub open: bool,
    pub ticket: u64,
    pub target: ThreadChoiceView,
    pub choices: Vec<ThreadChoiceView>,
    pub load_error: Option<String>,
    pub notice: Option<FeedbackNotice>,
    pub sent: Option<FeedbackNotice>,
    pub show_empty: bool,
    /// Comments, as the header counts drafts. The note is not one.
    pub count: usize,
    pub send_label: &'static str,
    pub send_description: String,
    pub can_copy: bool,
    pub can_send: bool,
    pub sending: bool,
}

fn web_link(url: &str) -> Option<&str> {
    (url.starts_with("https://") || url.starts_with("http://"))
        .then_some(url)
        .filter(|url| !url.chars().any(|c| c.is_control() || c.is_whitespace()))
}

fn failure_notice(failure: &Failure, selected: Option<&ThreadInfo>) -> Option<FeedbackNotice> {
    let url = failure.thread_url().map(str::to_owned);
    match &failure.reason {
        DeliveryFailure::AwaitingUser => {
            let selected = selected?;
            let DeliveryTarget::Existing(thread) = &failure.target else {
                return None;
            };
            (selected.id == thread.id && selected.awaiting_user).then(|| FeedbackNotice {
                text: WAITING.into(),
                url,
                warning: true,
            })
        }
        DeliveryFailure::Answered => Some(FeedbackNotice {
            text: ANSWERED.into(),
            url,
            warning: true,
        }),
        DeliveryFailure::Unknown => Some(FeedbackNotice {
            text: if url.is_some() {
                UNKNOWN.into()
            } else {
                UNKNOWN_WITHOUT_LINK.into()
            },
            url,
            warning: true,
        }),
        DeliveryFailure::Failed(text) => Some(FeedbackNotice {
            text: text.clone(),
            url: None,
            warning: false,
        }),
    }
}

pub fn panel(state: &AppState) -> Option<FeedbackPanel> {
    let (repo, entry) = active(state)?;
    let checkout = WorkspaceIdentity::new(&repo.root, &entry.workspace);
    let session = state.feedback.sessions.get(&checkout)?;
    let open = state.feedback.open.as_ref() == Some(&checkout);
    let sending = state.feedback.sending(&checkout);
    let selected = selected_thread(session, entry);
    let new = session.manual == Some(Choice::New);
    let new_choice = ThreadChoiceView {
        id: None,
        label: "Nuevo hilo".into(),
        status: "",
        waiting: false,
        selected: new,
    };
    let mut choices: Vec<_> = available(session)
        .iter()
        .map(|thread| {
            choice_view(
                thread,
                selected.is_some_and(|selected| selected.id == thread.id),
            )
        })
        .collect();
    choices.push(new_choice.clone());
    let target = selected
        .map(|thread| choice_view(thread, true))
        .unwrap_or_else(|| {
            if new {
                new_choice
            } else {
                ThreadChoiceView {
                    id: None,
                    label: if session.loading {
                        "Buscando hilos…"
                    } else {
                        "Elige un hilo"
                    }
                    .into(),
                    status: "",
                    waiting: false,
                    selected: false,
                }
            }
        });
    let review = &entry.review;
    let count = review.drafts.len();
    let has_sent_comments = !review.sent_comments.is_empty();
    let can_copy = count > 0 || !review.note.trim().is_empty();
    let sent = session
        .sent
        .as_ref()
        .filter(|_| !can_copy || entry.review_error.is_some())
        .map(|thread| FeedbackNotice {
            text: format!("Enviado a «{}»", thread.title),
            url: web_link(&thread.url).map(str::to_owned),
            warning: false,
        });
    let notice = session
        .failure
        .as_ref()
        .and_then(|failure| failure_notice(failure, selected))
        .or_else(|| {
            let thread = selected.filter(|thread| thread.awaiting_user)?;
            Some(FeedbackNotice {
                text: WAITING.into(),
                url: web_link(&thread.url).map(str::to_owned),
                warning: true,
            })
        });
    let head = displayed_head(state, &checkout);
    let blocker = send_blocker(state, session, entry, &checkout, head.as_ref(), selected);
    let can_send = open && blocker.is_none();
    let send_label = if sending {
        "Enviando…"
    } else if can_send {
        match session.failure.as_ref().map(|failure| &failure.reason) {
            Some(DeliveryFailure::Unknown) => "Reenviar",
            Some(DeliveryFailure::Failed(_)) => "Reintentar",
            _ => "Enviar",
        }
    } else {
        "Enviar"
    };
    let send_description = blocker.unwrap_or("").to_string();
    Some(FeedbackPanel {
        open,
        ticket: session.ticket,
        target,
        choices,
        load_error: session.lookup_error.clone(),
        notice,
        show_empty: count == 0 && sent.is_none() && !has_sent_comments,
        sent,
        count,
        send_label,
        send_description,
        sending,
        can_copy,
        can_send,
    })
}
