fn main() {
    // The migrations are in the program, so a new one has to build it again.
    println!("cargo:rerun-if-changed=migrations");
}
