//! 实时刷新事件通知模块
//!
//! 当用量数据发生变化（会话同步、CC Switch 导入、日汇总归档）时，
//! 向前端发送 `usage-updated` 事件（带 200ms 防抖合并），单元测试中安全空操作。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use tauri::{AppHandle, Emitter};

/// 前端监听的事件名
pub const EVENT_USAGE_UPDATED: &str = "usage-updated";

/// 防抖窗口：合并 200ms 内的多次通知
const DEBOUNCE_WINDOW: Duration = Duration::from_millis(200);

static APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();
static EMIT_SCHEDULED: AtomicBool = AtomicBool::new(false);

/// 在应用 setup 阶段调用一次，注入 AppHandle。
pub fn init(handle: AppHandle) {
    if APP_HANDLE.set(handle).is_err() {
        log::debug!("usage_events::init 重复调用，已忽略");
    } else {
        log::info!("[usage-event] AppHandle 已注入，usage-updated 事件推送启用");
    }
}

/// 通知前端有新的使用数据写入。
///
/// 在单元测试或 setup 之前调用时安全空操作，绝不阻塞调用线程。
pub fn notify_log_recorded() {
    #[cfg(test)]
    TEST_NOTIFY_COUNT.with(|count| count.set(count.get().saturating_add(1)));

    let Some(handle) = APP_HANDLE.get() else {
        return;
    };

    if EMIT_SCHEDULED.swap(true, Ordering::AcqRel) {
        return;
    }

    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(DEBOUNCE_WINDOW).await;
        EMIT_SCHEDULED.store(false, Ordering::Release);

        if let Err(e) = handle.emit(EVENT_USAGE_UPDATED, ()) {
            log::warn!("emit {EVENT_USAGE_UPDATED} 失败: {e}");
        }
    });
}

#[cfg(test)]
thread_local! {
    static TEST_NOTIFY_COUNT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) fn take_test_notify_count() -> u32 {
    TEST_NOTIFY_COUNT.with(|count| count.replace(0))
}
