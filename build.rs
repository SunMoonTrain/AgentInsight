fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    let mut r = winresource::WindowsResource::new();
    // 编号 1：程序图标，托盘也用它
    r.set_icon_with_id("icons/icon.ico", "1").set("ProductName", "AgentInsight").set("FileDescription", "AgentInsight");
    r.compile().expect("写入图标和版本信息失败");
}
