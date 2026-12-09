use super::{Host, action, foreground};

impl Host {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub(crate) fn wake<'a>(&'a self, target: &mut Vec<rustix::event::PollFd<'a>>) -> bool {
        let mut ready = self.publishing;
        self.mounts.events(target);
        target.extend(self.launches.values().map(action::launch::Launch::event));
        for pane in self.panes.values() {
            if let Some(process) = &pane.process {
                let writing = !pane.input.is_empty() || !pane.replies.is_empty();
                ready |= process.events(target, writing, pane.receiving());
            }
        }
        ready
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub(crate) fn wake(&self, target: &mut Vec<*mut std::ffi::c_void>) -> bool {
        let mut ready = self.publishing;
        target.extend(self.launches.values().map(action::launch::Launch::event));
        for pane in self.panes.values() {
            let Some(process) = &pane.process else {
                continue;
            };
            let writing = !pane.input.is_empty() || !pane.replies.is_empty();
            let reading = pane.receiving();
            let consuming = process.readable(reading);
            ready |= consuming || (writing && process.writable());
            process.events(target, writing, reading);
        }
        ready
    }

    pub(crate) fn deadline(&self) -> Option<std::time::Instant> {
        let deadline = self
            .foreground
            .values()
            .map(foreground::Pending::deadline)
            .chain(self.panes.values().filter_map(|pane| {
                let hold = pane.release();
                pane.process
                    .as_ref()
                    .and_then(crate::keeper::Runner::deadline)
                    .into_iter()
                    .chain(hold)
                    .min()
            }))
            .min();
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        let deadline = deadline.into_iter().chain(self.mounts.deadline()).min();
        deadline
    }
}
