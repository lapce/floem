use floem::Application;

pub mod files;

fn main() {
    Application::launch(files::files_view);
}
