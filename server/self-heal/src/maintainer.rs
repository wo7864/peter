//! Maintainer 오케스트레이터:
//! - Tier 1(규칙 패치) / Tier 2(동적 스크립트) / Strategy(자율 전략 메모리)
//! - Tier 3(Rust 워크트리 패치 via Gemini CLI `agy` / `codex` → fmt/clippy/test → Blue-Green 업그레이드)

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use agent::{Scheduler, SessionManager};
use domain::{event::AgentEvent, ids::ScheduleId, schedule::ScheduleUpdate};
use dynamic_tools::DynamicToolRegistry;
use tokio::process::Command;

use crate::{
    bundle::DiagnosticBundle,
    guard,
    state::{HealTier, RollbackRef},
};

const PAUSE_WAIT_TIMEOUT: Duration = Duration::from_secs(120);
const MAINTAINER_SESSION_TIMEOUT: Duration = Duration::from_secs(300);
const TIER3_CODEX_TIMEOUT: Duration = Duration::from_secs(600);
const CARGO_CHECK_TIMEOUT: Duration = Duration::from_secs(240);

#[derive(Debug, Clone)]
pub enum Tier3Runner {
    Agy { bin: PathBuf, model: String },
    Codex { bin: PathBuf, home: PathBuf },
}

#[derive(Debug, Clone)]
pub struct Tier3Config {
    pub repo_root: PathBuf,
    pub runner: Tier3Runner,
    pub enabled: bool,
    /// `agy -p`·`codex exec` 호출을 남길 추적.
    pub tracing: Option<Arc<agent::trace::Tracing>>,
}

#[derive(Debug, Clone)]
pub struct MaintainerOutcome {
    pub tier: HealTier,
    pub rollback_ref: RollbackRef,
    pub summary: String,
    pub diagnosis: Option<String>,
    pub changes: Vec<String>,
    pub requires_upgrade_restart: bool,
}

/// 대상 예약을 `enabled=false`로 일시정지하고, 실행 중인 세션과 `DEVICE_TURN`이 풀릴 때까지 대기한다.
pub async fn pause_schedule_and_wait(
    scheduler: &Arc<Scheduler>,
    schedule_id: &str,
) -> Result<(), String> {
    let id = ScheduleId::new(schedule_id.to_owned());
    scheduler
        .update(
            &id,
            ScheduleUpdate {
                name: None,
                prompt: None,
                interval_minutes: None,
                daily_at: None,
                enabled: Some(false),
            },
        )
        .map_err(|error| format!("예약 일시정지 실패({schedule_id}): {error}"))?;

    let started = tokio::time::Instant::now();
    loop {
        let running = scheduler
            .list()
            .ok()
            .and_then(|list| {
                list.into_iter()
                    .find(|s| s.schedule.id.as_str() == schedule_id)
            })
            .is_some_and(|s| s.running);
        let device_busy = inflation_rpg::is_device_busy();
        if !running && !device_busy {
            return Ok(());
        }
        if started.elapsed() >= PAUSE_WAIT_TIMEOUT {
            return Err("대상 예약 세션 또는 기기 잠금이 120초 안에 끝나지 않았습니다.".into());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// 대상 예약을 다시 켠다(`enabled=true`).
pub fn resume_schedule(scheduler: &Arc<Scheduler>, schedule_id: &str) -> Result<(), String> {
    let id = ScheduleId::new(schedule_id.to_owned());
    scheduler
        .update(
            &id,
            ScheduleUpdate {
                name: None,
                prompt: None,
                interval_minutes: None,
                daily_at: None,
                enabled: Some(true),
            },
        )
        .map_err(|error| format!("예약 재개 실패({schedule_id}): {error}"))?;
    Ok(())
}

/// Tier 1(규칙 패치) / Tier 2(동적 스크립트) / Strategy(전략 메모) Maintainer 세션을 실행하고 변경 내역을 감지한다.
pub async fn run_tier12_maintainer_session(
    sessions: &Arc<SessionManager>,
    dynamic_tools: &Arc<DynamicToolRegistry>,
    rules_path: &Path,
    strategy_path: &Path,
    bundle: &DiagnosticBundle,
) -> Result<Option<MaintainerOutcome>, String> {
    let rules_before_existed = rules_path.is_file();
    let rules_before_raw = std::fs::read_to_string(rules_path).ok();
    let strategy_before_raw = std::fs::read_to_string(strategy_path).ok();
    let tools_before: BTreeMap<String, Option<String>> = dynamic_tools
        .list_records()
        .into_iter()
        .map(|r| (r.manifest.name, r.backups.first().cloned()))
        .collect();

    let prompt = build_maintainer_prompt(bundle);
    let session = sessions
        .create_game()
        .map_err(|error| format!("Maintainer 세션 생성 실패: {error}"))?;
    let sid = session.id().clone();
    tracing::info!(
        incident = %bundle.incident_id,
        category = ?bundle.incident.category,
        session = %sid,
        "started self-evolution maintainer session"
    );
    session.send(prompt);

    let started = tokio::time::Instant::now();
    tokio::time::sleep(Duration::from_millis(500)).await;
    while session.is_running() {
        if started.elapsed() >= MAINTAINER_SESSION_TIMEOUT {
            session.cancel();
            return Err("Maintainer 세션이 5분 시간 한도를 초과했습니다.".into());
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }

    let final_text = collect_session_text(sessions, &sid);
    let diagnosis = extract_diagnosis(&final_text);

    let mut rollbacks: Vec<RollbackRef> = Vec::new();
    let mut changes: Vec<String> = Vec::new();
    let mut primary_tier: Option<HealTier> = None;

    // 1) Tier 1 변화 감지: rules 파일이 바뀌었는가?
    let rules_after_raw = std::fs::read_to_string(rules_path).ok();
    if rules_after_raw != rules_before_raw && rules_after_raw.is_some() {
        let backup = inflation_rpg::rules::list_backups(rules_path)
            .into_iter()
            .next();
        rollbacks.push(RollbackRef::RulesBackup {
            backup,
            was_new_file: !rules_before_existed,
        });
        changes.push("Tier 1 규칙(`inflation-rpg-rules.json`) 패치".into());
        primary_tier = Some(HealTier::Rules);
    }

    // 2) Tier 2 변화 감지: 동적 도구가 생성·갱신되었는가?
    let tools_after = dynamic_tools.list_records();
    for rec in tools_after {
        match tools_before.get(&rec.manifest.name) {
            None => {
                changes.push(format!("Tier 2 동적 도구 생성: `{}`", rec.manifest.name));
                rollbacks.push(RollbackRef::DynamicTool {
                    name: rec.manifest.name,
                    backup: None,
                    was_created: true,
                });
                primary_tier = Some(HealTier::DynamicScript);
            }
            Some(prev_backup) if rec.backups.first() != prev_backup.as_ref() => {
                changes.push(format!("Tier 2 동적 도구 수정: `{}`", rec.manifest.name));
                rollbacks.push(RollbackRef::DynamicTool {
                    name: rec.manifest.name,
                    backup: rec.backups.first().cloned(),
                    was_created: false,
                });
                primary_tier = Some(HealTier::DynamicScript);
            }
            _ => {}
        }
    }

    // 3) Strategy 계층 변화 감지: 자율 전략 메모(`inflation-rpg-strategy.md`)가 바뀌었는가?
    let strategy_after_raw = std::fs::read_to_string(strategy_path).ok();
    if strategy_after_raw != strategy_before_raw
        && let Some(ref after_text) = strategy_after_raw
    {
        if let Err(err) = guard::check_text_safety("strategy_notes", after_text) {
            restore_strategy_file(strategy_path, strategy_before_raw.as_deref());
            return Err(err);
        }
        changes.push("자율 전략 메모(`inflation-rpg-strategy.md`) 갱신".into());
        rollbacks.push(RollbackRef::StrategyUpdate {
            strategy_file_before: strategy_before_raw,
            schedule_prompt_before: None,
            schedule_id: bundle.incident.schedule_id.clone(),
        });
        if primary_tier.is_none() {
            primary_tier = Some(HealTier::Strategy);
        }
    }

    if !rollbacks.is_empty() {
        let rollback_ref = if rollbacks.len() == 1 {
            rollbacks.remove(0)
        } else {
            RollbackRef::Composite { items: rollbacks }
        };
        let tier = primary_tier.unwrap_or(HealTier::Strategy);
        return Ok(Some(MaintainerOutcome {
            tier,
            rollback_ref,
            summary: summarize_text(&final_text, &changes.join(", ")),
            diagnosis,
            changes,
            requires_upgrade_restart: false,
        }));
    }

    if final_text.contains("[ESCALATE_RUST]") {
        tracing::info!(
            incident = %bundle.incident_id,
            "maintainer explicitly escalated to tier 3 rust"
        );
        return Ok(None);
    }

    Err(format!(
        "Maintainer가 규칙·동적 도구·전략 메모를 변경하지 않았습니다. 응답 요약: {}",
        summarize_text(&final_text, "(응답 없음)")
    ))
}

/// Tier 3 Rust 코드 수정: 격리 git 워크트리에서 `agy -p` / `codex exec`로 수정 → 안전 검사 → fmt/clippy/test → 커밋·병합.
pub async fn run_tier3_rust_patch(
    tier3: &Tier3Config,
    bundle: &DiagnosticBundle,
) -> Result<MaintainerOutcome, String> {
    if !tier3.enabled {
        return Err("Tier 3 Rust 자동 수정이 비활성화되어 있습니다.".into());
    }
    let repo = &tier3.repo_root;
    if !repo.join(".git").exists() {
        return Err(format!(
            "git 저장소 루트({})를 찾지 못해 Tier 3을 실행할 수 없습니다.",
            repo.display()
        ));
    }

    let current_branch = git_stdout(repo, &["rev-parse", "--abbrev-ref", "HEAD"]).await?;
    let branch_name = format!("self-heal/{}", bundle.incident_id);
    let wt_dir = repo
        .parent()
        .unwrap_or(repo)
        .join(format!(".self-heal-wt-{}", bundle.incident_id));

    git_run(
        repo,
        &[
            "worktree",
            "add",
            "-b",
            &branch_name,
            &wt_dir.to_string_lossy(),
            "HEAD",
        ],
    )
    .await?;

    let outcome = execute_in_worktree(tier3, &wt_dir, &branch_name, &current_branch, bundle).await;

    let _ = git_run(
        repo,
        &["worktree", "remove", "--force", &wt_dir.to_string_lossy()],
    )
    .await;

    outcome
}

async fn execute_in_worktree(
    tier3: &Tier3Config,
    wt_dir: &Path,
    branch_name: &str,
    target_branch: &str,
    bundle: &DiagnosticBundle,
) -> Result<MaintainerOutcome, String> {
    let prompt = format!(
        "You are Peter's Tier-3 Rust Self-Evolution Maintainer running in an isolated git worktree.\n\
         Incident ID: {}\n\
         Category: {:?}\n\
         Incident Key: {}\n\
         Reason: {}\n\
         Diagnostic bundle JSON: {}\n\
         Rules:\n\
         1. Inspect the bundle JSON (especially `tool_summary`, `journal_runs`, `baseline`, `live_observe`) and identify the exact Rust root cause.\n\
         2. Make the minimal, clean Rust fix under `server/` (and optional docs under `playbooks/`). Never use `unsafe`, `.unwrap()`, or `.expect()` in non-test code.\n\
         3. Add a unit test reproducing the observed failure or bottleneck.\n\
         4. NEVER modify `.env`, `scripts/`, `server/self-heal/src/guard.rs`, `agent.db`, or run destructive commands (no adb uninstall/install, pm clear, rm -rf).\n\
         5. Do not leave temporary `#[ignore]` device tests behind.\n\
         6. To finish quickly, only run targeted `cargo test -p <crate> --lib` if needed; do NOT run full `cargo test --workspace` (the orchestrator runs fmt/clippy/test automatically).",
        bundle.incident_id,
        bundle.incident.category,
        bundle.incident.incident_key,
        bundle.incident.reason,
        bundle.bundle_dir.join("bundle.json").display()
    );

    let (runner_label, mut cmd) = match &tier3.runner {
        Tier3Runner::Agy { bin, model } => {
            let mut c = command(bin);
            c.current_dir(wt_dir)
                .args([
                    "-p",
                    &prompt,
                    "--model",
                    model,
                    "--dangerously-skip-permissions",
                    "--disable-slash-commands",
                    "--output-format",
                    "json",
                    "--print-timeout",
                    "10m",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            ("agy -p", c)
        }
        Tier3Runner::Codex { bin, home } => {
            let mut c = command(bin);
            c.args([
                "exec",
                "--cd",
                &wt_dir.to_string_lossy(),
                "--sandbox",
                "workspace-write",
                &prompt,
            ])
            .env("CODEX_HOME", home)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
            ("codex exec", c)
        }
    };

    let start_ms = domain::sys::now_millis();
    let output = tokio::time::timeout(TIER3_CODEX_TIMEOUT, cmd.output())
        .await
        .map_err(|_| format!("Tier 3 {runner_label} 시간 초과(10분)"))
        .and_then(|output| {
            output.map_err(|error| format!("Tier 3 {runner_label} 실행 실패: {error}"))
        });
    if let Some(tracing) = &tier3.tracing {
        trace_tier3(
            tracing,
            tier3,
            runner_label,
            &prompt,
            start_ms,
            &output,
            bundle,
        );
    }
    let output = output?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else {
            stdout.trim()
        };
        return Err(format!("Tier 3 {runner_label} 실패:\n{detail}"));
    }

    let _ = git_run(wt_dir, &["checkout", "--", "web/src/shared/types"]).await;

    let status_out = git_stdout(wt_dir, &["status", "--porcelain"]).await?;
    let changed_files: Vec<String> = status_out
        .lines()
        .filter_map(|line| {
            let trimmed = line.get(3..)?.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        })
        .collect();
    let crates = guard::validate_rust_patch_paths(&changed_files)?;

    let diff_text = git_stdout(wt_dir, &["diff"]).await?;
    guard::check_text_safety("tier3 git diff", &diff_text)?;

    let server_dir = wt_dir.join("server");
    if !crates.is_empty() {
        let mut fmt_args = vec!["fmt".to_owned()];
        for c in &crates {
            fmt_args.push("-p".to_owned());
            fmt_args.push(c.clone());
        }
        run_cargo(&server_dir, &fmt_args).await?;
    }

    let mut clippy_args: Vec<String> = vec!["clippy".to_owned()];
    if crates.is_empty() {
        clippy_args.push("--workspace".to_owned());
    } else {
        for c in &crates {
            clippy_args.push("-p".to_owned());
            clippy_args.push(c.clone());
        }
    }
    clippy_args.extend(["--all-targets", "--", "-D", "warnings"].map(str::to_owned));
    run_cargo(&server_dir, &clippy_args).await?;

    let mut test_args: Vec<String> = vec!["test".to_owned()];
    if crates.is_empty() {
        test_args.push("--workspace".to_owned());
    } else {
        for c in &crates {
            test_args.push("-p".to_owned());
            test_args.push(c.clone());
        }
    }
    run_cargo(&server_dir, &test_args).await?;

    let _ = git_run(wt_dir, &["checkout", "--", "web/src/shared/types"]).await;

    git_run(wt_dir, &["add", "-A"]).await?;
    let commit_msg = format!(
        "self-heal({}): {}",
        bundle.incident_id, bundle.incident.incident_key
    );
    git_run(wt_dir, &["commit", "-m", &commit_msg]).await?;
    let commit_sha = git_stdout(wt_dir, &["rev-parse", "HEAD"]).await?;

    git_run(&tier3.repo_root, &["merge", "--ff-only", branch_name]).await?;

    let short_sha = &commit_sha[..commit_sha.len().min(8)];
    Ok(MaintainerOutcome {
        tier: HealTier::RustCode,
        rollback_ref: RollbackRef::GitCommit {
            commit_sha: commit_sha.clone(),
            branch: target_branch.to_owned(),
        },
        summary: format!(
            "Tier 3 Rust 패치 검증 통과(fmt/clippy/test) 및 커밋 적용: {short_sha} ({})",
            changed_files.join(", ")
        ),
        diagnosis: Some(format!(
            "Tier 3 ({runner_label}) Rust 패치 적용: {}",
            bundle.incident.reason
        )),
        changes: changed_files
            .into_iter()
            .map(|f| format!("Rust 파일 수정: `{f}` (커밋 {short_sha})"))
            .collect(),
        requires_upgrade_restart: true,
    })
}

/// 롤백 실행(Tier 1 규칙 백업 / Tier 2 동적 도구 / Strategy 전략 메모 / Composite / Tier 3 `git revert`).
pub async fn apply_rollback(
    rollback_ref: &RollbackRef,
    rules_path: &Path,
    strategy_path: &Path,
    dynamic_tools: &Arc<DynamicToolRegistry>,
    scheduler: &Arc<Scheduler>,
    repo_root: Option<&Path>,
) -> Result<(String, bool), String> {
    let items: Vec<&RollbackRef> = match rollback_ref {
        RollbackRef::Composite { items } => items.iter().rev().collect(),
        other => vec![other],
    };
    let mut messages = Vec::new();
    let mut needs_restart = false;

    for item in items {
        match item {
            RollbackRef::RulesBackup {
                backup,
                was_new_file,
            } => {
                if *was_new_file && backup.is_none() {
                    let _ = inflation_rpg::rules::reset_to_default(rules_path)?;
                    messages.push("Tier 1 규칙을 기본값으로 자동 롤백했습니다.".into());
                } else {
                    let restored = inflation_rpg::rules::rollback(rules_path, backup.as_deref())?;
                    messages.push(format!(
                        "Tier 1 규칙을 백업 `{restored}`으로 자동 롤백했습니다."
                    ));
                }
            }
            RollbackRef::DynamicTool {
                name,
                backup,
                was_created,
            } => {
                if *was_created {
                    let _ = dynamic_tools.delete(name)?;
                    messages.push(format!(
                        "Tier 2 신규 동적 도구 `{name}`을 제거(롤백)했습니다."
                    ));
                } else {
                    let restored = dynamic_tools.rollback(name, backup.as_deref()).await?;
                    messages.push(format!(
                        "Tier 2 동적 도구 `{name}`을 백업 `{restored}`으로 롤백했습니다."
                    ));
                }
            }
            RollbackRef::StrategyUpdate {
                strategy_file_before,
                schedule_prompt_before,
                schedule_id,
            } => {
                restore_strategy_file(strategy_path, strategy_file_before.as_deref());
                if let Some(prev_prompt) = schedule_prompt_before {
                    let _ = scheduler.update(
                        &ScheduleId::new(schedule_id.clone()),
                        ScheduleUpdate {
                            name: None,
                            prompt: Some(prev_prompt.clone()),
                            interval_minutes: None,
                            daily_at: None,
                            enabled: None,
                        },
                    );
                }
                messages.push(
                    "자율 전략 메모(`inflation-rpg-strategy.md`)를 이전 상태로 자동 롤백했습니다."
                        .into(),
                );
            }
            RollbackRef::GitCommit { commit_sha, .. } => {
                let repo = repo_root.ok_or_else(|| {
                    "repo_root가 설정되지 않아 git revert를 수행할 수 없습니다.".to_owned()
                })?;
                git_run(repo, &["revert", "--no-edit", commit_sha]).await?;
                messages.push(format!(
                    "Tier 3 Rust 커밋 `{}`을 `git revert`하고 이전 바이너리 슬롯으로 롤백합니다.",
                    &commit_sha[..commit_sha.len().min(8)]
                ));
                needs_restart = true;
            }
            RollbackRef::Composite { .. } => {}
        }
    }
    Ok((messages.join(" | "), needs_restart))
}

fn restore_strategy_file(strategy_path: &Path, before: Option<&str>) {
    match before {
        Some(prev) => {
            let _ = std::fs::write(strategy_path, prev);
        }
        None => {
            let _ = std::fs::remove_file(strategy_path);
        }
    }
}

fn build_maintainer_prompt(bundle: &DiagnosticBundle) -> String {
    let live_summary = bundle
        .live_observe
        .as_ref()
        .map(|v| {
            serde_json::to_string_pretty(v)
                .unwrap_or_default()
                .chars()
                .take(1800)
                .collect::<String>()
        })
        .unwrap_or_else(|| {
            bundle
                .live_observe_error
                .clone()
                .unwrap_or_else(|| "(관찰 실패)".into())
        });

    if bundle
        .incident
        .category
        .requires_quantitative_verification()
    {
        let baseline_json = bundle
            .baseline
            .as_ref()
            .and_then(|b| serde_json::to_string_pretty(b).ok())
            .unwrap_or_else(|| "{}".into());
        let tool_stats_json = serde_json::to_string_pretty(&bundle.tool_summary)
            .unwrap_or_else(|_| "[]".into())
            .chars()
            .take(1800)
            .collect::<String>();
        let route_advisor_src = bundle
            .dynamic_tool_sources
            .get("irpg_route_advisor")
            .cloned()
            .unwrap_or_else(|| "(없음)".into());
        let strategy_notes = bundle
            .strategy_notes
            .clone()
            .unwrap_or_else(|| "(아직 자율 전략 메모 없음)".into());
        let schedule_prompt = bundle
            .schedule_prompt
            .as_deref()
            .unwrap_or("(없음)")
            .chars()
            .take(1500)
            .collect::<String>();

        return format!(
            "너는 Peter의 자율 자기개선(Self-Evolution) Maintainer 에이전트다.\n\
             게임 플레이 중 **{}**가 감지되었다. 진단 번들을 분석해 근본 원인이 **전략·동적 도구·규칙 계층**인지 **Rust 시스템 코드 계층**인지 판정하고, 다음 판부터 정량 지표(평균/최고 레벨, 골드, 장비 구매/해금, 신규 보스, 이동 타임아웃율)가 실제로 개선되도록 최소·정확한 수정을 적용하라.\n\n\
             ## 인시던트 정보\n\
             - ID: {}\n\
             - 분류: {} (`{}`)\n\
             - 감지 사유: {}\n\
             - 최근 판/오류 근거: {:?}\n\n\
             ## 개선 전 정량 기준선 (Baseline)\n```json\n{}\n```\n\n\
             ## 최근 세션 도구 호출 통계\n```json\n{}\n```\n\n\
             ## 현재 자율 전략 메모 (`inflation-rpg-strategy.md`)\n```\n{}\n```\n\n\
             ## 현재 예약 프롬프트 요약\n```\n{}\n```\n\n\
             ## 현재 동적 도구 `irpg_route_advisor/tool.mjs`\n```js\n{}\n```\n\n\
             ## 최근 저널 발췌\n```\n{}\n```\n\n\
             ## 현재 라이브 화면\n```json\n{}\n```\n\n\
             ## 자율 개선 행동 지침\n\
             1. **원인 진단**: 왜 성장이 멈췄거나 병목이 생겼는지 한 문단으로 정리하라(예: 맵 4↔1 이동 중 BP 낭비, 돈벌이 세팅/캐릭터 3 미활용, 보너스 타일 미활용, 잘못된 루트 추천, `irpg_goto`/`irpg_boss` Rust 버그 등).\n\
             2. **전략·도구·규칙 계층 해결 가능 시 (즉시 적용)**:\n\
                - `irpg_strategy_update`: 다음 판부터 `irpg_journal`에 자동 주입될 구체적 돌파 전략(목표 골드·캐릭터·돈벌이 루트·BP 절약 규칙·우선 구매 장비)을 갱신하라.\n\
                - `dyn_tool_upsert`: `irpg_route_advisor`의 분기/추천 로직이 정체 원인이면 단위 테스트(`test.mjs`)와 함께 개선하라.\n\
                - `irpg_rules_patch`: 화면 판별/좌표/팝업 규칙 보완이 필요하면 패치하라.\n\
                (필요하면 `irpg_strategy_update`와 `dyn_tool_upsert`를 함께 적용할 수 있으며, 검증 실패 시 모두 자동 롤백된다.)\n\
             3. **Rust 시스템 코드 버그가 근본 원인일 때**:\n\
                - 전략/동적 도구 수정으로 해결 불가능한 `server/inflation-rpg` 코어 문제(예: `nav.rs` 경계 반복 타임아웃, `shop.rs` 파싱 오류)라면 파일 수정 없이 응답 끝에 정확히 `[ESCALATE_RUST]`와 구체적 코드 원인을 남겨 Tier 3 자동 Rust 패치로 에스컬레이션하라.\n\n\
             ## 최종 응답 형식\n\
             응답은 게임존이 구조화해 보여 주므로 `원인: …` `조치: …` `다음: …` 세 줄(각 한 문장)로 시작하라. 설명은 그 뒤에 덧붙인다.\n\n\
             ## 절대 금지\n\
             - 앱 재설치·제거·재패키징·`pm clear`·DB 초기화·저널 삭제/덮어쓰기 금지.",
            bundle.incident.category.label(),
            bundle.incident_id,
            bundle.incident.category.label(),
            bundle.incident.incident_key,
            bundle.incident.reason,
            bundle.incident.sample_errors,
            baseline_json,
            tool_stats_json,
            strategy_notes,
            schedule_prompt,
            route_advisor_src,
            bundle.journal_tail,
            live_summary,
        );
    }

    format!(
        "너는 Peter의 자동 Maintainer 에이전트다. 반복 실패·정체를 진단하고 최소 변경으로 복구하라.\n\n\
         ## 인시던트 정보\n\
         - ID: {}\n\
         - 키: `{}`\n\
         - 원인 감지: {}\n\
         - 실패 예시: {:?}\n\n\
         ## 현재 라이브 화면 관찰(OCR·HUD)\n```json\n{}\n```\n\n\
         ## 최근 저널 발췌\n```\n{}\n```\n\n\
         ## 수정 우선순위 (반드시 순서 준수)\n\
         1. **1단계 규칙 패치 (`irpg_rules_get` → `irpg_rules_patch`)**: 화면 판별(`screen_rules`), 팝업 자동 닫기(`auto_dismiss`), 새 판 전이(`new_run_actions`), 버튼 좌표(`buttons`), 확장 맵·보스(`extra_maps`/`extra_bosses`)로 해결 가능하면 이것으로 해결하고 실제로 해당 도구를 한 번 호출해 검증한다.\n\
         2. **2단계 동적 스크립트 (`dyn_tool_upsert`) / 전략 메모 (`irpg_strategy_update`)**: 1단계 규칙으로 풀 수 없는 다단계 흐름이면 단위 테스트(`test.mjs`)를 포함한 동적 도구를 작성·활성화한다.\n\
         3. **3단계 에스컬레이션**: 1·2단계로 구조적으로 해결 불가능한 Rust 코어 버그일 때만 응답 끝에 정확히 `[ESCALATE_RUST]`와 원인을 남긴다.\n\n\
         ## 최종 응답 형식\n\
         응답은 게임존이 구조화해 보여 주므로 `원인: …` `조치: …` `다음: …` 세 줄(각 한 문장)로 시작하라. 설명은 그 뒤에 덧붙인다.\n\n\
         ## 절대 금지\n\
         - 앱 재설치·제거·재패키징·저장 데이터 삭제(`pm clear`)·DB 초기화·저널 삭제 금지.\n\
         - 불필요한 반복 호출 금지. 원인이 불명확하면 `irpg_observe(include_screenshot: true)`로 화면을 확인하라.",
        bundle.incident_id,
        bundle.incident.incident_key,
        bundle.incident.reason,
        bundle.incident.sample_errors,
        live_summary,
        bundle.journal_tail
    )
}

/// Tier 3 CLI 호출 한 번을 모델 호출 구간(추적의 뿌리)으로 남긴다.
fn trace_tier3(
    tracing: &agent::trace::Tracing,
    tier3: &Tier3Config,
    runner_label: &str,
    prompt: &str,
    start_ms: u64,
    output: &Result<std::process::Output, String>,
    bundle: &DiagnosticBundle,
) {
    use domain::trace::{Span, SpanKind};

    let (model, provider) = match &tier3.runner {
        Tier3Runner::Agy { model, .. } => (model.clone(), "gemini"),
        Tier3Runner::Codex { .. } => ("codex".to_owned(), "codex"),
    };
    let error = match output {
        Ok(output) if output.status.success() => None,
        Ok(output) => Some(format!("exit status {}", output.status)),
        Err(error) => Some(error.clone()),
    };
    let reply = output
        .as_ref()
        .ok()
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned());
    let trace = agent::trace::TurnTrace::new();
    tracing.record(Span {
        trace_id: trace.trace_id,
        id: trace.root_id,
        parent: None,
        name: format!("self-heal tier3 ({runner_label})"),
        kind: SpanKind::Generation,
        start_ms,
        end_ms: domain::sys::now_millis(),
        session: Some(format!("self-heal/{}", bundle.incident_id)),
        input: Some(prompt.to_owned()),
        output: reply,
        model: Some(model),
        error,
        metadata: vec![
            ("provider".into(), provider.into()),
            ("role".into(), "self_heal".into()),
            ("turn_kind".into(), "fresh".into()),
            ("retry".into(), "false".into()),
            ("failover".into(), "false".into()),
            ("incident".into(), bundle.incident_id.clone()),
            ("prompt_chars".into(), prompt.chars().count().to_string()),
            (
                "est_tokens_message".into(),
                agent::estimate_tokens(prompt).to_string(),
            ),
        ],
        tags: vec![
            "role:self_heal".into(),
            format!("cli:{provider}"),
            "turn:fresh".into(),
        ],
        ..Span::default()
    });
}

fn extract_diagnosis(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(600).collect())
    }
}

fn collect_session_text(sessions: &Arc<SessionManager>, id: &domain::ids::SessionId) -> String {
    let Ok(events) = sessions.saved_events(id) else {
        return String::new();
    };
    let mut out = String::new();
    for entry in events {
        if let AgentEvent::TextDelta { text } = entry.event {
            out.push_str(&text);
        }
    }
    out
}

fn summarize_text(text: &str, fallback: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.chars().take(400).collect()
    }
}

/// 창을 띄우지 않는 하위 프로세스.
fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    domain::sys::hide_window(command.as_std_mut());
    command
}

async fn git_run(cwd: &Path, args: &[&str]) -> Result<(), String> {
    let output = command("git")
        .args(args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|error| format!("git {:?} 실행 실패: {error}", args))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git {:?} 실패: {}", args, stderr.trim()));
    }
    Ok(())
}

async fn git_stdout(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let output = command("git")
        .args(args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|error| format!("git {:?} 실행 실패: {error}", args))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git {:?} 실패: {}", args, stderr.trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

async fn run_cargo(server_dir: &Path, args: &[String]) -> Result<(), String> {
    let mut cmd = command("cargo");
    cmd.args(args)
        .current_dir(server_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(CARGO_CHECK_TIMEOUT, cmd.output())
        .await
        .map_err(|_| format!("cargo {:?} 시간 초과", args))?
        .map_err(|error| format!("cargo {:?} 실행 실패: {error}", args))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "cargo {:?} 검증 실패:\n{}",
            args,
            stderr.chars().take(2000).collect::<String>()
        ));
    }
    Ok(())
}
