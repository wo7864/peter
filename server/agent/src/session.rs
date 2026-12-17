//! 세션: 대화 이력을 가진 액터. 사용자 메시지를 받아 턴을 실행하고, 이벤트를 로그에 남긴다.
//! 세션 메타데이터, 이벤트, 대화 상태는 `SessionStore`에 저장해 서버를 재시작해도 이어 간다.

use domain::sys::lock;
use domain::sys::now_millis;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use domain::{
    event::{AgentEvent, EventSink, ImageAttachment, MessageFrom, SessionEvent, TurnEndReason},
    game::GAME_BACKEND,
    ids::SessionId,
    session::{JOBS_BACKEND, LEDGER_BACKEND, MAIL_BACKEND, SessionMeta, TOKENS_BACKEND, SessionStore, StoreError, StoredAttachment},
};
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;

use crate::{
    conversation::{
        AttachedImage, BackendInfo, Conversation, ConversationFactory, ConversationOptions, Inbox,
        StateSaver, TurnContext, TurnMessage, TurnOptions,
    },
    event_log::EventLog,
    git::{self, RemoveError, Worktree},
};

/// 첨부 이미지 1장당 최대 크기(10 MB).
pub const MAX_ATTACHMENT_BYTES: usize = 10 * 1024 * 1024;
/// 메시지 1건당 최대 이미지 수.
pub const MAX_ATTACHMENTS_PER_MESSAGE: usize = 10;

/// 대화가 턴 도중에 알려 주는 상태를 저장소에 바로 쓴다.
struct StoreSaver {
    store: Arc<dyn SessionStore>,
    id: SessionId,
}

impl StateSaver for StoreSaver {
    fn save(&self, state: &serde_json::Value) {
        if let Err(error) = self.store.save_state(&self.id, state) {
            tracing::warn!(%error, session = %self.id, "failed to save the conversation state");
        }
    }
}

/// 제목으로 쓸 첫 사용자 메시지의 최대 글자 수.
const TITLE_CHARS: usize = 40;
const INTERRUPTED_MESSAGE: &str = "서버가 재시작되어 진행 중이던 턴이 중단되었습니다.";

/// 턴마다 사용자 메시지 앞에 붙일 현재 시각 줄을 만든다(예: `Current time: 2026-12-01 (Tue) 14:05 Asia/Seoul`).
/// 시스템 프롬프트에 넣지 않는 것은 프롬프트 캐시를 깨지 않기 위해서다.
pub type Clock = Arc<dyn Fn() -> String + Send + Sync>;

/// 턴 하나가 끝났다는 알림(푸시 알림용).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnNotice {
    pub session: SessionId,
    pub title: Option<String>,
    /// 작업 폴더가 있는 세션(코딩 세션)인지.
    pub coding: bool,
    pub reason: TurnEndReason,
    /// 이번 턴에 모델이 쓴 글(오류면 오류 글).
    pub text: String,
    /// 턴이 끝날 때 이 세션을 앞에 띄워 보고 있던 화면이 있었는지.
    pub watched: bool,
}

/// 턴 알림 채널 크기. 받는 쪽이 늦으면 오래된 알림부터 버린다.
const NOTICE_BUFFER: usize = 64;

pub struct Session {
    id: SessionId,
    log: Arc<EventLog>,
    inbox: mpsc::UnboundedSender<TurnMessage>,
    cancel: Arc<Mutex<CancellationToken>>,
    running: Arc<AtomicBool>,
    meta: Arc<Mutex<SessionMeta>>,
    store: Arc<dyn SessionStore>,
    /// 이 세션을 앞에 띄워 보고 있는 화면 수.
    viewers: Arc<AtomicUsize>,
}

/// 화면이 세션을 보고 있는 동안 쥐고 있는 표시. 놓으면(drop) 보는 화면 수가 준다.
pub struct Viewing(Arc<AtomicUsize>);

impl Drop for Viewing {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Session {
    fn spawn(
        meta: SessionMeta,
        conversation: Box<dyn Conversation>,
        log: Arc<EventLog>,
        store: Arc<dyn SessionStore>,
        clock: Option<Clock>,
        notices: broadcast::Sender<TurnNotice>,
    ) -> Self {
        let (inbox, receiver) = mpsc::unbounded_channel();
        let session = Self {
            id: meta.id.clone(),
            log,
            inbox,
            cancel: Arc::new(Mutex::new(CancellationToken::new())),
            running: Arc::new(AtomicBool::new(false)),
            meta: Arc::new(Mutex::new(meta)),
            store,
            viewers: Arc::new(AtomicUsize::new(0)),
        };
        tokio::spawn(run_actor(
            Actor {
                id: session.id.clone(),
                conversation,
                log: Arc::clone(&session.log),
                store: Arc::clone(&session.store),
                cancel_slot: Arc::clone(&session.cancel),
                running: Arc::clone(&session.running),
                clock,
                meta: Arc::clone(&session.meta),
                viewers: Arc::clone(&session.viewers),
                notices,
            },
            receiver,
        ));
        session
    }

    pub fn id(&self) -> &SessionId {
        &self.id
    }

    pub fn log(&self) -> &EventLog {
        &self.log
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn meta(&self) -> SessionMeta {
        lock(&self.meta).clone()
    }

    /// 화면이 이 세션을 앞에 띄워 보기 시작한다. 돌려받은 표시를 놓으면 끝난다.
    /// 보고 있는 화면이 있으면 턴이 끝나도 푸시 알림을 보내지 않는다.
    pub fn view(&self) -> Viewing {
        self.viewers.fetch_add(1, Ordering::SeqCst);
        Viewing(Arc::clone(&self.viewers))
    }

    /// 이 대화를 앞에 띄워 보고 있는 화면이 있는지.
    pub fn is_watched(&self) -> bool {
        self.viewers.load(Ordering::SeqCst) > 0
    }

    /// 사용자 메시지를 보낸다. 턴이 진행 중이면 다음 모델 요청에 함께 들어간다.
    pub fn send(&self, text: String) {
        self.send_as_with_attachments(text.clone(), text, None, Vec::new());
    }

    /// 첨부 이미지와 함께 사용자 메시지를 보낸다.
    pub fn send_with_attachments(&self, text: String, attachments: Vec<StoredAttachment>) {
        self.send_as_with_attachments(text.clone(), text, None, attachments);
    }

    /// 화면에는 `shown`을 보여 주고 모델에는 `text`를 보낸다(프로젝트 맥락을 덧붙일 때 등).
    pub fn send_as(&self, shown: String, text: String, from: Option<MessageFrom>) {
        self.send_as_with_attachments(shown, text, from, Vec::new());
    }

    /// 화면에는 `shown`과 `attachments` 메타데이터를 보여 주고, 모델에는 `text`와 로컬 이미지 경로를 보낸다.
    pub fn send_as_with_attachments(
        &self,
        shown: String,
        text: String,
        from: Option<MessageFrom>,
        attachments: Vec<StoredAttachment>,
    ) {
        self.send_with_options(shown, text, from, attachments, TurnOptions::default());
    }

    /// [`Self::send_as_with_attachments`]에 실행 설정(추론 강도, 도구 제한, 새 세션 조건)을 더한다.
    pub fn send_with_options(
        &self,
        shown: String,
        text: String,
        from: Option<MessageFrom>,
        attachments: Vec<StoredAttachment>,
        options: TurnOptions,
    ) {
        if from.is_none() {
            if shown.trim().is_empty() && !attachments.is_empty() {
                let fallback = if attachments.len() == 1 {
                    "이미지 첨부".to_owned()
                } else {
                    format!("이미지 {}장 첨부", attachments.len())
                };
                self.ensure_title(&fallback);
            } else {
                self.ensure_title(&shown);
            }
        }
        let event_attachments = attachments.iter().map(|a| a.attachment.clone()).collect();
        let turn_images = attachments
            .into_iter()
            .map(|a| AttachedImage {
                path: PathBuf::from(a.path),
                media_type: a.attachment.media_type,
                name: a.attachment.name,
            })
            .collect();
        self.log.emit(AgentEvent::UserMessage {
            text: shown,
            queued: self.is_running(),
            from,
            attachments: event_attachments,
            voice_ms: options.voice_ms,
        });
        // 수신 쪽 액터는 세션이 살아 있는 동안 종료되지 않는다.
        let _ = self.inbox.send(TurnMessage {
            text,
            images: turn_images,
            options,
        });
    }

    /// 제목을 바꾼다(프로젝트 스레드처럼 첫 메시지보다 나은 이름이 있을 때).
    pub fn set_title(&self, title: &str) {
        if let Err(error) = self.store.set_title(&self.id, title) {
            tracing::error!(%error, session = %self.id, "failed to save the session title");
        }
        lock(&self.meta).title = Some(title.to_owned());
    }

    /// 진행 중인 턴을 중단한다. 진행 중이 아니면 아무 일도 하지 않는다.
    pub fn cancel(&self) {
        lock(&self.cancel).cancel();
    }

    /// 제목이 아직 없으면 첫 사용자 메시지로 만든다.
    fn ensure_title(&self, text: &str) {
        let mut meta = lock(&self.meta);
        if meta.title.is_some() {
            return;
        }
        let title = make_title(text);
        if let Err(error) = self.store.set_title(&self.id, &title) {
            tracing::error!(%error, session = %self.id, "failed to save the session title");
        }
        meta.title = Some(title);
    }
}

/// 공백을 하나로 줄이고 앞부분만 남긴다.
fn make_title(text: &str) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = words.chars();
    let mut title: String = chars.by_ref().take(TITLE_CHARS).collect();
    if chars.next().is_some() {
        title.push('…');
    }
    title
}

struct Actor {
    id: SessionId,
    conversation: Box<dyn Conversation>,
    log: Arc<EventLog>,
    store: Arc<dyn SessionStore>,
    cancel_slot: Arc<Mutex<CancellationToken>>,
    running: Arc<AtomicBool>,
    clock: Option<Clock>,
    meta: Arc<Mutex<SessionMeta>>,
    viewers: Arc<AtomicUsize>,
    notices: broadcast::Sender<TurnNotice>,
}

impl Actor {
    fn meta_backend(&self) -> String {
        lock(&self.meta).backend.clone()
    }
}

async fn run_actor(mut actor: Actor, mut inbox: mpsc::UnboundedReceiver<TurnMessage>) {
    while let Some(first) = inbox.recv().await {
        let mut messages: Vec<TurnMessage> = actor
            .clock
            .as_ref()
            .map(|clock| TurnMessage::text(clock()))
            .into_iter()
            .collect();
        messages.push(first);
        messages.extend(inbox.drain());
        // 프로젝트 대화는 역할을 이미 달아 보낸다. 나머지는 백엔드로 정한다.
        let default_role = match actor.meta_backend().as_str() {
            GAME_BACKEND => "game_zone",
            LEDGER_BACKEND => "ledger",
            TOKENS_BACKEND => "tokens",
            JOBS_BACKEND => "jobs",
            MAIL_BACKEND => "mail",
            _ => "chat",
        };
        if let Some(head) = messages.first_mut() {
            head.options
                .trace
                .role
                .get_or_insert_with(|| default_role.to_owned());
        }

        let cancel = CancellationToken::new();
        *lock(&actor.cancel_slot) = cancel.clone();
        actor.running.store(true, Ordering::SeqCst);

        if let Some(commit) = take_checkpoint(&actor.id, &actor.meta).await {
            actor.log.emit(AgentEvent::Checkpoint { commit });
        }

        let saver = StoreSaver {
            store: Arc::clone(&actor.store),
            id: actor.id.clone(),
        };
        let context = TurnContext {
            inbox: &mut inbox,
            sink: actor.log.as_ref(),
            cancel: &cancel,
            session_id: &actor.id,
            state: &saver,
        };
        let reason = actor.conversation.run_turn(messages, context).await;
        tracing::debug!(?reason, "turn finished");

        if let Err(error) = actor
            .store
            .save_state(&actor.id, &actor.conversation.state())
        {
            tracing::error!(%error, session = %actor.id, "failed to save the conversation state");
        }
        actor.running.store(false, Ordering::SeqCst);

        let (title, coding) = {
            let meta = lock(&actor.meta);
            (meta.title.clone(), meta.work_dir.is_some())
        };
        // 받는 쪽이 없으면 실패하지만 알림일 뿐이라 무시한다.
        let _ = actor.notices.send(TurnNotice {
            session: actor.id.clone(),
            title,
            coding,
            reason,
            text: actor.log.last_turn_text(),
            watched: actor.viewers.load(Ordering::SeqCst) > 0,
        });
    }
}

/// 작업 폴더가 git 저장소면 턴 전 상태를 체크포인트로 남긴다. 저장소가 아니거나 실패하면 `None`.
async fn take_checkpoint(id: &SessionId, meta: &Mutex<SessionMeta>) -> Option<String> {
    let dir = PathBuf::from(lock(meta).work_dir.clone()?);
    let session = id.as_str().to_owned();
    let result = tokio::task::spawn_blocking(move || {
        git::toplevel(&dir).ok_or_else(|| "not a git repository".to_owned())?;
        git::checkpoint(&dir, &session)
    })
    .await;
    match result {
        Ok(Ok(commit)) => Some(commit),
        Ok(Err(error)) => {
            tracing::debug!(%error, session = %id, "no checkpoint for this turn");
            None
        }
        Err(error) => {
            tracing::warn!(%error, session = %id, "checkpoint task failed");
            None
        }
    }
}

impl Inbox for mpsc::UnboundedReceiver<TurnMessage> {
    fn drain(&mut self) -> Vec<TurnMessage> {
        std::iter::from_fn(|| self.try_recv().ok()).collect()
    }
}

#[derive(Debug, Clone)]
pub struct SessionSummary {
    pub meta: SessionMeta,
    pub running: bool,
}

/// 세션 생성·조회·삭제. 저장된 세션은 처음 조회할 때 되살린다.
pub struct SessionManager {
    factory: Box<dyn ConversationFactory>,
    /// 게임존 세션 전용 백엔드. 없으면 게임 세션을 만들거나 되살리지 않는다.
    game: Option<Box<dyn ConversationFactory>>,
    /// 가계부 대화 전용 백엔드(가계부 도구만 있다).
    ledger: Option<Box<dyn ConversationFactory>>,
    tokens: Option<Box<dyn ConversationFactory>>,
    jobs: Option<Box<dyn ConversationFactory>>,
    mail: Option<Box<dyn ConversationFactory>>,
    /// 가계부 대화 메시지에 보고 있는 달의 요약을 붙이는 공급자.
    ledger_context: Option<Arc<dyn crate::LedgerContext>>,
    store: Arc<dyn SessionStore>,
    live: Mutex<HashMap<SessionId, Arc<Session>>>,
    clock: Option<Clock>,
    /// 세션 전용 워크트리를 만들 폴더. 없으면 워크트리를 만들지 않는다.
    worktrees: Option<PathBuf>,
    /// 첨부 이미지를 저장할 폴더.
    attachments_dir: PathBuf,
    notices: broadcast::Sender<TurnNotice>,
}

/// [`SessionManager::delete`]의 결과.
#[derive(Debug, PartialEq, Eq)]
pub enum DeleteOutcome {
    Deleted,
    NotFound,
    /// 세션 워크트리에 커밋하지 않은 변경이 있어 지우지 않았다.
    Dirty,
}

impl SessionManager {
    pub fn new(factory: impl ConversationFactory + 'static, store: Arc<dyn SessionStore>) -> Self {
        Self {
            factory: Box::new(factory),
            game: None,
            ledger: None,
            tokens: None,
            jobs: None,
            mail: None,
            ledger_context: None,
            store,
            live: Mutex::new(HashMap::new()),
            clock: None,
            worktrees: None,
            attachments_dir: std::env::temp_dir().join("peter-attachments"),
            notices: broadcast::channel(NOTICE_BUFFER).0,
        }
    }

    /// 첨부 이미지를 저장할 폴더를 지정한다.
    pub fn with_attachments_dir(mut self, dir: PathBuf) -> Self {
        self.attachments_dir = dir;
        self
    }

    /// 세션의 첨부 이미지를 검증 후 디스크와 저장소에 기록한다.
    pub fn save_attachment(
        &self,
        session_id: &SessionId,
        media_type: &str,
        name: Option<String>,
        bytes: &[u8],
    ) -> Result<StoredAttachment, String> {
        let (normalized_type, ext) = normalize_image_type(media_type)
            .ok_or_else(|| format!("지원하지 않는 이미지 형식입니다: {media_type}"))?;
        if bytes.is_empty() {
            return Err("이미지 데이터가 비어 있습니다.".into());
        }
        if bytes.len() > MAX_ATTACHMENT_BYTES {
            return Err(format!(
                "이미지 크기는 최대 {}MB까지 지원합니다.",
                MAX_ATTACHMENT_BYTES / (1024 * 1024)
            ));
        }
        let dir = self.session_attachments_dir(session_id)?;
        std::fs::create_dir_all(&dir)
            .map_err(|error| format!("첨부 폴더를 만들지 못했습니다: {error}"))?;
        let id = uuid::Uuid::new_v4().to_string();
        let file_path = dir.join(format!("{id}.{ext}"));
        std::fs::write(&file_path, bytes)
            .map_err(|error| format!("첨부 이미지를 저장하지 못했습니다: {error}"))?;
        let clean_name = name
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty())
            .map(|n| n.chars().take(120).collect());
        let record = StoredAttachment {
            attachment: ImageAttachment {
                id,
                media_type: normalized_type.to_owned(),
                name: clean_name,
                size: bytes.len() as u64,
            },
            session_id: session_id.clone(),
            path: file_path.to_string_lossy().into_owned(),
            created_at: now_millis(),
        };
        if let Err(error) = self.store.save_attachment(&record) {
            let _ = std::fs::remove_file(&file_path);
            return Err(format!("첨부 메타데이터를 저장하지 못했습니다: {error}"));
        }
        Ok(record)
    }

    /// 저장된 첨부 이미지 메타데이터를 읽는다.
    pub fn get_attachment(
        &self,
        session_id: &SessionId,
        id: &str,
    ) -> Result<Option<StoredAttachment>, StoreError> {
        self.store.get_attachment(session_id, id)
    }

    fn session_attachments_dir(&self, session_id: &SessionId) -> Result<PathBuf, String> {
        let raw = session_id.as_str();
        if raw.is_empty()
            || !raw
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
        {
            return Err("잘못된 세션 ID입니다.".into());
        }
        Ok(self.attachments_dir.join(raw))
    }

    /// 게임존 세션을 돌릴 백엔드를 붙인다.
    pub fn with_game_factory(mut self, factory: impl ConversationFactory + 'static) -> Self {
        self.game = Some(Box::new(factory));
        self
    }

    /// 게임존 세션을 만든다. 기본 백엔드(라우터 등)로는 대신하지 않는다.
    pub fn create_game(&self) -> Result<Arc<Session>, StoreError> {
        self.create_with(
            SessionId::new(uuid::Uuid::new_v4().to_string()),
            ConversationOptions::default(),
            None,
            Some(GAME_BACKEND),
        )
    }

    /// 가계부 대화를 돌릴 백엔드를 붙인다.
    pub fn with_ledger_factory(mut self, factory: impl ConversationFactory + 'static) -> Self {
        self.ledger = Some(Box::new(factory));
        self
    }

    /// 가계부 대화 메시지에 월 요약을 붙이는 공급자를 정한다.
    pub fn with_ledger_context(mut self, context: Arc<dyn crate::LedgerContext>) -> Self {
        self.ledger_context = Some(context);
        self
    }

    pub(crate) fn ledger_context(&self) -> Option<&dyn crate::LedgerContext> {
        self.ledger_context.as_deref()
    }

    /// 가계부 대화를 만든다. 기본 백엔드로는 대신하지 않는다(가계부 도구가 없다).
    pub fn create_ledger(&self) -> Result<Arc<Session>, StoreError> {
        self.create_with(
            SessionId::new(uuid::Uuid::new_v4().to_string()),
            ConversationOptions::default(),
            None,
            Some(LEDGER_BACKEND),
        )
    }

    /// 토큰 상담을 돌릴 백엔드를 붙인다.
    pub fn with_tokens_factory(mut self, factory: impl ConversationFactory + 'static) -> Self {
        self.tokens = Some(Box::new(factory));
        self
    }

    /// 토큰 상담을 만든다. 기본 백엔드로는 대신하지 않는다(토큰 도구가 없다).
    pub fn create_tokens(&self) -> Result<Arc<Session>, StoreError> {
        self.create_with(
            SessionId::new(uuid::Uuid::new_v4().to_string()),
            ConversationOptions::default(),
            None,
            Some(TOKENS_BACKEND),
        )
    }

    /// 구직 대화를 돌릴 백엔드를 붙인다.
    pub fn with_jobs_factory(mut self, factory: impl ConversationFactory + 'static) -> Self {
        self.jobs = Some(Box::new(factory));
        self
    }

    /// 구직 대화를 만든다. 기본 백엔드로는 대신하지 않는다(구직 도구가 없다).
    pub fn create_jobs(&self) -> Result<Arc<Session>, StoreError> {
        self.create_with(
            SessionId::new(uuid::Uuid::new_v4().to_string()),
            ConversationOptions::default(),
            None,
            Some(JOBS_BACKEND),
        )
    }

    /// 메일 분류를 돌릴 백엔드를 붙인다.
    pub fn with_mail_factory(mut self, factory: impl ConversationFactory + 'static) -> Self {
        self.mail = Some(Box::new(factory));
        self
    }

    /// 메일 분류용 대화를 만든다. 기본 백엔드로는 대신하지 않는다(도구가 없어야 한다).
    pub fn create_mail(&self) -> Result<Arc<Session>, StoreError> {
        self.create_with(
            SessionId::new(uuid::Uuid::new_v4().to_string()),
            ConversationOptions::default(),
            None,
            Some(MAIL_BACKEND),
        )
    }

    /// 게임존 세션인지.
    pub fn is_game(&self, id: &SessionId) -> bool {
        matches!(self.store.get(id), Ok(Some(meta)) if meta.backend == GAME_BACKEND)
    }

    pub fn is_ledger(&self, id: &SessionId) -> bool {
        matches!(self.store.get(id), Ok(Some(meta)) if meta.backend == LEDGER_BACKEND)
    }

    fn factory_for(&self, backend: &str) -> Option<&dyn ConversationFactory> {
        match backend {
            GAME_BACKEND => self.game.as_deref(),
            LEDGER_BACKEND => self.ledger.as_deref(),
            TOKENS_BACKEND => self.tokens.as_deref(),
            JOBS_BACKEND => self.jobs.as_deref(),
            MAIL_BACKEND => self.mail.as_deref(),
            _ => Some(self.factory.as_ref()),
        }
    }

    /// 모든 세션의 턴 끝 알림.
    pub fn subscribe_turns(&self) -> broadcast::Receiver<TurnNotice> {
        self.notices.subscribe()
    }

    /// 저장소 폴더로 만든 세션은 `dir` 아래에 전용 워크트리·브랜치를 만들어 그곳에서 일한다.
    pub fn with_worktrees(mut self, dir: PathBuf) -> Self {
        self.worktrees = Some(dir);
        self
    }

    /// 턴마다 사용자 메시지 앞에 현재 시각 줄을 붙인다.
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = Some(clock);
        self
    }

    /// 세션을 돌리는 백엔드.
    /// 지금 모델을 쓸 수 없으면 그 이유.
    pub fn unavailable_reason(&self) -> Option<String> {
        self.factory.unavailable_reason()
    }

    pub fn backend(&self) -> BackendInfo {
        self.factory.info()
    }

    /// 세션마다 작업 폴더를 정할 수 있는지.
    pub fn supports_work_dir(&self) -> bool {
        self.factory.supports_work_dir()
    }

    pub fn create(&self, options: ConversationOptions) -> Result<Arc<Session>, StoreError> {
        self.create_with(
            SessionId::new(uuid::Uuid::new_v4().to_string()),
            options,
            None,
            None,
        )
    }

    /// `dir`에서 일하는 세션을 만든다. `dir`이 git 저장소 안이고 `worktree`가 참이면(워크트리 폴더가
    /// 설정된 경우) 저장소의 현재 HEAD에서 세션 전용 브랜치·워크트리를 만들어 그곳을 작업 폴더로 쓴다.
    pub fn create_in(&self, dir: &Path, worktree: bool) -> Result<Arc<Session>, String> {
        let id = SessionId::new(uuid::Uuid::new_v4().to_string());
        let repo = if worktree { git::toplevel(dir) } else { None };
        let made = match (repo, &self.worktrees) {
            (Some(repo), Some(root)) => {
                let short: String = id.as_str().chars().take(8).collect();
                let name = repo
                    .file_name()
                    .map_or_else(|| "repo".into(), |name| name.to_string_lossy().into_owned());
                Some(git::add_worktree(
                    &repo,
                    &root.join(format!("{name}-{short}")),
                    &format!("peter/{short}"),
                )?)
            }
            _ => None,
        };
        let work_dir = made
            .as_ref()
            .map_or_else(|| dir.to_path_buf(), |made| made.path.clone());
        let options = ConversationOptions {
            work_dir: Some(work_dir),
        };
        self.create_with(id, options, made.clone(), None)
            .map_err(|error| {
                if let Some(made) = &made {
                    let _ = git::remove_worktree(made, true);
                }
                error.to_string()
            })
    }

    fn create_with(
        &self,
        id: SessionId,
        options: ConversationOptions,
        worktree: Option<Worktree>,
        special: Option<&str>,
    ) -> Result<Arc<Session>, StoreError> {
        let name = special.unwrap_or_default();
        let factory = self
            .factory_for(name)
            .ok_or_else(|| StoreError(format!("{name} backend is not configured")))?;
        let mut info = factory.info();
        if special.is_some() {
            info.backend = name.into();
        }
        let meta = SessionMeta {
            id,
            created_at: now_millis(),
            title: None,
            backend: info.backend,
            model: info.model,
            work_dir: options
                .work_dir
                .as_ref()
                .map(|dir| dir.to_string_lossy().into_owned()),
            repo: worktree
                .as_ref()
                .map(|made| made.repo.to_string_lossy().into_owned()),
            branch: worktree.map(|made| made.branch),
        };
        self.store.create(&meta)?;
        let log = Arc::new(EventLog::persistent(
            meta.id.clone(),
            Arc::clone(&self.store),
            Vec::new(),
        ));
        let id = meta.id.clone();
        let conversation = factory.create(&options);
        // 첫 턴이 끝나기 전에 서버가 꺼져도 대화(백엔드의 대화 키 등)를 이어 가도록 바로 저장한다.
        if let Err(error) = self.store.save_state(&id, &conversation.state()) {
            tracing::warn!(%error, session = %id, "failed to save the initial conversation state");
        }
        let session = Arc::new(Session::spawn(
            meta,
            conversation,
            log,
            Arc::clone(&self.store),
            self.clock.clone(),
            self.notices.clone(),
        ));
        lock(&self.live).insert(id, Arc::clone(&session));
        Ok(session)
    }

    /// 실행 중인 세션, 또는 저장소에서 되살린 세션.
    pub fn get(&self, id: &SessionId) -> Option<Arc<Session>> {
        let mut live = lock(&self.live);
        if let Some(session) = live.get(id) {
            return Some(Arc::clone(session));
        }
        match self.restore(id) {
            Ok(Some(session)) => {
                let session = Arc::new(session);
                live.insert(id.clone(), Arc::clone(&session));
                Some(session)
            }
            Ok(None) => None,
            Err(error) => {
                tracing::error!(%error, session = %id, "failed to restore the session");
                None
            }
        }
    }

    fn restore(&self, id: &SessionId) -> Result<Option<Session>, StoreError> {
        let Some(meta) = self.store.get(id)? else {
            return Ok(None);
        };
        let saved = self.store.events(id)?;
        let interrupted = has_unfinished_turn(&saved);
        let options = ConversationOptions {
            work_dir: meta.work_dir.as_ref().map(PathBuf::from),
        };
        let Some(factory) = self.factory_for(&meta.backend) else {
            return Ok(None);
        };
        let conversation = match self.store.load_state(id)? {
            Some(state) => factory.restore(state, &options).unwrap_or_else(|error| {
                tracing::warn!(%error, session = %id, "cannot restore the conversation; starting fresh");
                factory.create(&options)
            }),
            None => factory.create(&options),
        };
        let log = Arc::new(EventLog::persistent(
            id.clone(),
            Arc::clone(&self.store),
            saved,
        ));
        if interrupted {
            log.emit(AgentEvent::Error {
                message: INTERRUPTED_MESSAGE.into(),
            });
            log.emit(AgentEvent::TurnFinished {
                reason: TurnEndReason::Cancelled,
            });
        }
        Ok(Some(Session::spawn(
            meta,
            conversation,
            log,
            Arc::clone(&self.store),
            self.clock.clone(),
            self.notices.clone(),
        )))
    }

    /// 서버가 꺼지며 중단된 턴 가운데 `within` 안에 시작한 것을 이어서 한다. 세션을 되살려
    /// (중단 표시가 남는다) 원래 요청을 담은 이어 하기 메시지를 보낸다. 이어 간 세션 id를 돌려준다.
    /// 최근에 만든 세션부터 `RESUME_SCAN`개만 살핀다.
    pub fn resume_interrupted(&self, within: std::time::Duration) -> Vec<SessionId> {
        let metas = match self.store.list() {
            Ok(metas) => metas,
            Err(error) => {
                tracing::warn!(%error, "cannot list sessions to resume");
                return Vec::new();
            }
        };
        let since =
            now_millis().saturating_sub(u64::try_from(within.as_millis()).unwrap_or(u64::MAX));
        let mut resumed = Vec::new();
        for meta in metas.into_iter().take(RESUME_SCAN) {
            if lock(&self.live).contains_key(&meta.id) {
                continue;
            }
            let Ok(events) = self.store.events(&meta.id) else {
                continue;
            };
            let Some(texts) = interrupted_request(&events, since) else {
                continue;
            };
            // 라우터에서 돌던 게임 플레이는 이어 하지 않는다.
            if meta.backend != GAME_BACKEND && texts.iter().any(|text| text.contains("irpg_")) {
                continue;
            }
            let Some(session) = self.get(&meta.id) else {
                continue;
            };
            tracing::info!(session = %meta.id, "resuming an interrupted turn");
            session.send_as(
                RESUME_SHOWN.to_owned(),
                resume_message(&texts),
                Some(MessageFrom::Peter),
            );
            resumed.push(meta.id);
        }
        resumed
    }

    /// 메모리에 올라온 세션이 턴을 진행 중인지. 저장소에서 되살리지는 않는다.
    pub fn is_running(&self, id: &SessionId) -> bool {
        lock(&self.live)
            .get(id)
            .is_some_and(|session| session.is_running())
    }

    /// 현재 턴을 진행 중인 세션이 하나라도 있는지(안전 종료 드레인 대기용).
    pub fn any_running(&self) -> bool {
        lock(&self.live)
            .values()
            .any(|session| session.is_running())
    }

    /// 저장된 이벤트를 읽기만 한다(세션을 되살리지 않는다).
    /// 저장된 대화 상태(백엔드가 남긴 JSON). 맥락 크기 등을 볼 때 쓴다.
    pub fn saved_state(&self, id: &SessionId) -> Result<Option<serde_json::Value>, StoreError> {
        self.store.load_state(id)
    }

    pub fn saved_events(&self, id: &SessionId) -> Result<Vec<SessionEvent>, StoreError> {
        self.store.events(id)
    }

    /// 최근에 만든 세션이 먼저 온다.
    pub fn list(&self) -> Result<Vec<SessionSummary>, StoreError> {
        let live = lock(&self.live);
        Ok(self
            .store
            .list()?
            .into_iter()
            .map(|meta| SessionSummary {
                running: live
                    .get(&meta.id)
                    .is_some_and(|session| session.is_running()),
                meta,
            })
            .collect())
    }

    /// 세션을 지운다. 진행 중인 턴은 중단한다. 세션 전용 워크트리도 지우는데, 커밋하지 않은 변경이
    /// 있으면 `force`일 때만 지운다(아니면 아무것도 지우지 않고 [`DeleteOutcome::Dirty`]).
    pub fn delete(&self, id: &SessionId, force: bool) -> Result<DeleteOutcome, StoreError> {
        let Some(meta) = self.store.get(id)? else {
            if let Some(session) = lock(&self.live).remove(id) {
                session.cancel();
            }
            return Ok(DeleteOutcome::NotFound);
        };
        if let Some(worktree) = session_worktree(&meta) {
            if !force && git::is_dirty(&worktree.path).unwrap_or(false) {
                return Ok(DeleteOutcome::Dirty);
            }
            git::drop_checkpoints(&worktree.repo, id.as_str());
            if let Some(session) = lock(&self.live).remove(id) {
                session.cancel();
            }
            match git::remove_worktree(&worktree, true) {
                Ok(()) | Err(RemoveError::Dirty) => {}
                Err(RemoveError::Failed(error)) => {
                    tracing::warn!(%error, session = %id, "failed to remove the session worktree");
                }
            }
        } else {
            if let Some(session) = lock(&self.live).remove(id) {
                session.cancel();
            }
            if let Some(dir) = meta.work_dir.as_deref().map(Path::new)
                && dir.is_dir()
            {
                git::drop_checkpoints(dir, id.as_str());
            }
        }
        if let Some(state) = self.store.load_state(id)?
            && let Some(factory) = self.factory_for(&meta.backend)
        {
            factory.discard(&state);
        }
        self.store.delete(id)?;
        if let Ok(dir) = self.session_attachments_dir(id)
            && dir.is_dir()
            && let Err(error) = std::fs::remove_dir_all(&dir)
        {
            tracing::warn!(%error, session = %id, "failed to remove session attachments");
        }
        Ok(DeleteOutcome::Deleted)
    }
}

/// 메타데이터에 적힌 세션 전용 워크트리.
pub(crate) fn session_worktree(meta: &SessionMeta) -> Option<Worktree> {
    Some(Worktree {
        repo: PathBuf::from(meta.repo.as_ref()?),
        path: PathBuf::from(meta.work_dir.as_ref()?),
        branch: meta.branch.clone()?,
    })
}

/// 서버 시작 때 중단된 턴을 찾아볼 최근 세션 수.
const RESUME_SCAN: usize = 50;

/// 마지막 턴이 `since`(Unix 밀리초) 뒤에 시작해 끝나지 않았으면 그 턴의 사용자 메시지들.
fn interrupted_request(events: &[SessionEvent], since: u64) -> Option<Vec<String>> {
    if !has_unfinished_turn(events) {
        return None;
    }
    let tail_start = events
        .iter()
        .rposition(|entry| matches!(entry.event, AgentEvent::TurnFinished { .. }))
        .map_or(0, |at| at + 1);
    let tail = &events[tail_start..];
    let started = tail
        .iter()
        .find(|entry| matches!(entry.event, AgentEvent::TurnStarted))?;
    if started.at_ms.is_none_or(|at| at < since) {
        return None;
    }
    let texts: Vec<String> = tail
        .iter()
        .filter_map(|entry| match &entry.event {
            AgentEvent::UserMessage { text, .. } if text != RESUME_SHOWN => Some(text.clone()),
            _ => None,
        })
        .collect();
    (!texts.is_empty()).then_some(texts)
}

/// 이어 하기 메시지가 대화에 보이는 글. 다시 끊겨도 원래 요청에 섞지 않는다.
const RESUME_SHOWN: &str = "서버 재시작으로 끊긴 작업을 이어서 합니다.";

fn resume_message(texts: &[String]) -> String {
    format!(
        "[서버 재시작 후 이어 하기] 아래 요청을 처리하던 중 서버가 재시작되어 턴이 끊겼습니다.          이미 한 일은 대화 기록과 작업 폴더 상태로 확인하고, 남은 일을 이어서 끝내 주세요.

원래 요청:
{}",
        texts.join("

")
    )
}

/// 마지막 턴이 `TurnStarted` 뒤에 `TurnFinished` 없이 끝났는지.
pub(crate) fn has_unfinished_turn(events: &[SessionEvent]) -> bool {
    events
        .iter()
        .rev()
        .find_map(|entry| match entry.event {
            AgentEvent::TurnStarted => Some(true),
            AgentEvent::TurnFinished { .. } => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

/// 지원하는 이미지 MIME 타입을 정규화하고 파일 확장자를 돌려준다.
fn normalize_image_type(media_type: &str) -> Option<(&'static str, &'static str)> {
    match media_type.trim().to_ascii_lowercase().as_str() {
        "image/png" => Some(("image/png", "png")),
        "image/jpeg" | "image/jpg" => Some(("image/jpeg", "jpg")),
        "image/webp" => Some(("image/webp", "webp")),
        "image/gif" => Some(("image/gif", "gif")),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
