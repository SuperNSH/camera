use std::{
    future::Future,
    pin::pin,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
    thread::{self, Thread},
    time::{Duration, Instant},
};

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

pub(super) fn wait<F: Future>(future: F, limit: Duration) -> Option<F::Output> {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut context = Context::from_waker(&waker);
    let deadline = Instant::now() + limit;
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return Some(value);
        }
        thread::park_timeout(deadline.checked_duration_since(Instant::now())?);
    }
}

#[cfg(test)]
mod tests {
    use std::{future, sync::mpsc};

    use super::*;

    struct Answer(mpsc::Receiver<u8>, Option<mpsc::Sender<Waker>>);

    impl Future for Answer {
        type Output = u8;

        fn poll(mut self: std::pin::Pin<&mut Self>, context: &mut Context<'_>) -> Poll<u8> {
            if let Some(sender) = self.1.take() {
                sender.send(context.waker().clone()).expect("listener");
            }
            match self.0.try_recv() {
                Ok(value) => Poll::Ready(value),
                Err(_) => Poll::Pending,
            }
        }
    }

    #[test]
    fn an_answer_from_another_thread_is_returned() {
        let (answers, answered) = mpsc::channel();
        let (wakers, woken) = mpsc::channel::<Waker>();
        let other = thread::spawn(move || {
            let waker = woken.recv().expect("polled");
            answers.send(7).expect("waiting");
            waker.wake();
        });
        let answer = wait(Answer(answered, Some(wakers)), Duration::from_secs(30));
        other.join().expect("answered");
        assert_eq!(answer, Some(7));
    }

    #[test]
    fn no_answer_gives_up_at_the_limit() {
        let started = Instant::now();
        assert_eq!(
            wait(future::pending::<u8>(), Duration::from_millis(50)),
            None
        );
        assert!(started.elapsed() >= Duration::from_millis(50));
    }
}
