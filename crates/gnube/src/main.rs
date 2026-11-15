fn main() -> gtk::glib::ExitCode {
    use gtk::prelude::*;
    gnube::application::build(Box::new(gnube::context::Context::system)).run()
}
