// SPDX-License-Identifier: AGPL-3.0-only
//! Blocking work of a request (store lock, Argon2, files) must not hold an
//! executor thread: otherwise the watchdog sees a frozen executor and kills the service.

use std::future::Future;

use axum::{extract::Request, middleware::Next, response::Response};
use tokio::runtime::{Handle, RuntimeFlavor};

/// Runs `future` while yielding the executor thread at each turn (`block_in_place`): other
/// tasks continue, even if the manager waits for a lock. A wait (`await`) holds
/// no thread. Without a multi-thread executor (single-thread tests), the task is run as is.
pub async fn off_executor<F: Future>(future: F) -> F::Output {
    if Handle::current().runtime_flavor() != RuntimeFlavor::MultiThread {
        return future.await;
    }
    let mut future = std::pin::pin!(future);
    std::future::poll_fn(|context| tokio::task::block_in_place(|| future.as_mut().poll(context))).await
}

pub async fn middleware(request: Request, next: Next) -> Response {
    off_executor(next.run(request)).await
}
