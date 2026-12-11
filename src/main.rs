// Win32 分层窗口代码大量使用 FFI；这些函数返回的 BOOL 多为绘制提示，失败不影响主流程。
#![allow(unsafe_op_in_unsafe_fn, unused_must_use)]

mod ai;
mod app;
mod assets;
mod backup;
mod config;
mod pack;
mod pet;
mod storage;

fn main() {
    app::run();
}
