fn main() {
    #[cfg(feature = "gui")]
    slint_build::compile("ui/main.slint").expect("compile Toolbox UI");
}
