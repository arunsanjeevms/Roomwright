//! Does for the tests what the console does when OpenSSH asks for a password.

fn main() {
    if !rw_cloud::answer_if_asked() {
        std::process::exit(1);
    }
}
