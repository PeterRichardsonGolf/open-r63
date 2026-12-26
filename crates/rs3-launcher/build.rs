#[path = "../rs3-tools/git_commit.rs"]
mod git_commit;

fn main() {
    git_commit::tell_cargo();
    slint_build::compile("ui/app.slint").expect("the screens compile");
}
