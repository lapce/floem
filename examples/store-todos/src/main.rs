use floem_store::Store;
use store_todos::{App, app_view};

fn main() {
    floem::launch(|| app_view(Store::new(App::sample())));
}
