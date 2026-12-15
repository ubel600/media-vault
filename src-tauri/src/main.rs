// リリースビルド時に Windows のコンソールウィンドウを非表示にする
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    media_vault_lib::run()
}
