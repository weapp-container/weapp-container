//! Winsock readiness for the standard-library sockets owned by WebSurface.
use super::*;
use std::os::windows::io::AsRawSocket;
use windows_sys::Win32::Networking::WinSock::{
    WSAGetLastError, WSAPoll, POLLRDNORM, POLLWRNORM, SOCKET_ERROR, WSAEINTR, WSAPOLLFD,
};

impl WebSurface {
    pub(super) fn wait_for_socket_readiness(&mut self, timeout: Duration) -> io::Result<()> {
        // Mio's Windows IOCP backend requires I/O through its own socket
        // wrappers. This surface performs nonblocking std socket I/O, so wait
        // with Winsock directly and retain the original socket ownership.
        let mut sockets = Vec::with_capacity(MAX_HTTP_CONNECTIONS + 1);
        let mut add = |fd, events| {
            sockets.push(WSAPOLLFD {
                fd,
                events,
                revents: 0,
            })
        };
        if self.accepting {
            add(self.listener.as_raw_socket() as _, POLLRDNORM);
        }
        for request in &self.pending_requests {
            add(request.stream.as_raw_socket() as _, POLLRDNORM);
        }
        for response in &self.pending_responses {
            add(response.stream.as_raw_socket() as _, POLLWRNORM);
        }
        for client in &self.clients {
            let interest = POLLRDNORM
                | if client.pending.is_empty() {
                    0
                } else {
                    POLLWRNORM
                };
            add(client.stream.as_raw_socket() as _, interest);
        }
        if sockets.is_empty() {
            std::thread::sleep(timeout);
            return Ok(());
        }
        let milliseconds = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
        // SAFETY: every descriptor borrows a live socket owned by this
        // surface. WSAPoll only writes the initialized array during this call.
        let result = unsafe { WSAPoll(sockets.as_mut_ptr(), sockets.len() as u32, milliseconds) };
        if result == SOCKET_ERROR {
            let code = unsafe { WSAGetLastError() };
            if code != WSAEINTR {
                return Err(io::Error::from_raw_os_error(code));
            }
        }
        Ok(())
    }
}
