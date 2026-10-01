//! A request in flight: it ends with the reply, with a timeout, or when it is dropped, and
//! the last two tell the server (`$/cancelRequest`) so it can stop working on it.
//!
//! async-lsp numbers outgoing requests 0, 1, 2... in the order its loop takes them off its
//! channel, and does not say which number a request got. So requests are sent through
//! [`send`], which takes the next number and puts the request on the channel under one lock:
//! the number is then the id on the wire, and a cancel can name it.
use crate::client::{Note, Req, RequestError};
use async_lsp::ServerSocket;
use futures::{FutureExt, channel::oneshot};
use lsp_types::{CancelParams, NumberOrString, notification::Cancel, request::Request};
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    future::Future,
    pin::Pin,
    sync::{Arc, Condvar, Mutex},
    task::{Context, Poll},
    time::{Duration, Instant},
};

/// The queue is swept of finished requests' deadlines when it reaches this length.
const PURGE_AT: usize = 256;

/// Wakes futures at deadlines from one thread per server.
#[derive(Clone, Default)]
pub(crate) struct Timers(Arc<TimerShared>);

#[derive(Default)]
struct TimerShared {
    queue: Mutex<BinaryHeap<Reverse<Due>>>,
    wake: Condvar,
}

struct Due {
    at: Instant,
    tx: oneshot::Sender<()>,
}

impl PartialEq for Due {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at
    }
}
impl Eq for Due {}
impl PartialOrd for Due {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Due {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.at.cmp(&other.at)
    }
}

impl Timers {
    /// Starts the thread, which ends when the last handle is dropped.
    pub(crate) fn start(name: &str) -> std::io::Result<Timers> {
        let timers = Timers::default();
        let shared = timers.0.clone();
        std::thread::Builder::new()
            .name(format!("lsp timers {name}"))
            .spawn(move || {
                let mut queue = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
                // Only this thread holds the shared state: nobody can ask for a timer.
                while Arc::strong_count(&shared) > 1 {
                    let now = Instant::now();
                    while queue.peek().is_some_and(|Reverse(d)| d.at <= now) {
                        if let Some(Reverse(due)) = queue.pop() {
                            let _ = due.tx.send(());
                        }
                    }
                    let wait = queue
                        .peek()
                        .map_or(Duration::from_secs(1), |Reverse(d)| {
                            d.at.saturating_duration_since(now)
                        })
                        .min(Duration::from_secs(1));
                    queue = shared
                        .wake
                        .wait_timeout(queue, wait)
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
            })?;
        Ok(timers)
    }

    fn after(&self, limit: Duration) -> oneshot::Receiver<()> {
        let (tx, rx) = oneshot::channel();
        let at = Instant::now() + limit;
        let mut queue = self.0.queue.lock().unwrap_or_else(|e| e.into_inner());
        // Requests that ended long before their deadline leave their entries behind.
        if queue.len() >= PURGE_AT {
            queue.retain(|Reverse(d)| !d.tx.is_canceled());
        }
        queue.push(Reverse(Due { at, tx }));
        drop(queue);
        self.0.wake.notify_one();
        rx
    }
}

type Wire<T> = Pin<Box<dyn Future<Output = async_lsp::Result<T>> + Send>>;

enum State<T> {
    Waiting(Wire<T>),
    /// Answered (or refused: the loop was already gone) before the first poll returned: a
    /// fast server can reply between the send and the check for the reply.
    Answered(Option<async_lsp::Result<T>>),
    Finished,
}

/// The reply to a request. Dropping it before it ends cancels the request.
pub(crate) struct Pending<T> {
    id: i32,
    state: State<T>,
    timer: Option<oneshot::Receiver<()>>,
    socket: ServerSocket,
}

/// Send request `R` with the next id (`next`), and give up on it after `limit` (`None`:
/// never).
pub(crate) fn send<R: Request>(
    socket: &ServerSocket,
    next: &Mutex<i32>,
    timers: &Timers,
    params: R::Params,
    limit: Option<Duration>,
) -> Pending<R::Result>
where
    R::Result: Send + 'static,
{
    let mut next = next.lock().unwrap_or_else(|e| e.into_inner());
    let id = *next;
    let mut wire: Wire<R::Result> = {
        let socket = socket.clone();
        Box::pin(async move { socket.request::<Req<R>>(params).await })
    };
    // The request goes on the loop's channel when its future first runs: run it that far
    // now, while the number is ours. A waker that does nothing is fine, as the next poll
    // (with the real one) registers itself again.
    let state = match wire
        .as_mut()
        .poll(&mut Context::from_waker(futures::task::noop_waker_ref()))
    {
        Poll::Pending => {
            *next += 1;
            State::Waiting(wire)
        }
        Poll::Ready(out) => {
            *next += 1;
            State::Answered(Some(out))
        }
    };
    drop(next);
    Pending {
        id,
        state,
        timer: limit.map(|l| timers.after(l)),
        socket: socket.clone(),
    }
}

impl<T> Pending<T> {
    fn cancel(&self) {
        let _ = self.socket.notify::<Note<Cancel>>(CancelParams {
            id: NumberOrString::Number(self.id),
        });
    }
}

// The reply is only ever moved out, never pinned in place.
impl<T> Unpin for Pending<T> {}

impl<T> Future for Pending<T> {
    type Output = Result<T, RequestError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = &mut *self;
        match &mut this.state {
            State::Waiting(wire) => {
                if let Poll::Ready(out) = wire.poll_unpin(cx) {
                    this.state = State::Finished;
                    return Poll::Ready(out.map_err(RequestError::from));
                }
            }
            State::Answered(out) => {
                let out = out.take().unwrap_or(Err(async_lsp::Error::ServiceStopped));
                this.state = State::Finished;
                return Poll::Ready(out.map_err(RequestError::from));
            }
            State::Finished => return Poll::Ready(Err(RequestError::Stopped)),
        }
        match this.timer.as_mut().map(|t| t.poll_unpin(cx)) {
            Some(Poll::Ready(Ok(()))) => {
                this.cancel();
                this.state = State::Finished;
                return Poll::Ready(Err(RequestError::TimedOut));
            }
            // The timer thread is gone (the server is being dropped): no deadline now.
            Some(Poll::Ready(Err(_))) => this.timer = None,
            _ => {}
        }
        Poll::Pending
    }
}

impl<T> Drop for Pending<T> {
    fn drop(&mut self) {
        if matches!(self.state, State::Waiting(_)) {
            self.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadlines_of_finished_requests_do_not_pile_up() {
        let timers = Timers::start("t").unwrap();
        for _ in 0..10_000 {
            // Each request ends at once, long before its 60 s deadline.
            drop(timers.after(Duration::from_secs(60)));
        }
        let queued = timers.0.queue.lock().unwrap().len();
        assert!(queued <= PURGE_AT, "{queued} deadlines queued");
    }
}
