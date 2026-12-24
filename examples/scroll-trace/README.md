# Scroll trace

Records how smooth scrolling is, to compare systems and versions of floem.

1. Run `cargo run --release -p scroll-trace` from the root of the repository.
2. Scroll the list slowly, then fast, then one notch of the wheel at a time, with a pause of a second after each. Then press the button once and wait.
3. Send `scroll-trace.txt`, which is in the folder you ran it from. It holds times, distances, what the frames are timed by, the kind of system and processor, debug or release, and the window's scale, and nothing about you.
4. Say which computer and system it was, which screen and refresh rate, and what you scrolled with.
