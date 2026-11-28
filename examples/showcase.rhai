// 不需要任何素材的示範：owncut run examples/showcase.rhai
// 會在本資料夾產生 showcase.json（可用介面開啟）與 showcase.mp4。
new_project(1920, 1080, 30);
background("#0f172a");

let title = add_title("title", "OwnCut 示範", 0, 6);
animate_in(title, "pop", 0.7);
animate_out(title, "blur", 0.6);
animate_loop(title, "float", 2.5);

let sub = add_title("subtitle", "關鍵影格 × 動畫 × 特效", 0.8, 5.2);
animate_in(sub, "typewriter", 1.2);
animate_out(sub, "fade", 0.5);

let card = add_color("#2563eb", 0, 6);
set(card, "scale", 0.18);
keyframe(card, "x", 0.0, -0.38, "ease_in_out");
keyframe(card, "x", 3.0, 0.38, "bounce");
keyframe(card, "x", 6.0, -0.38);
keyframe(card, "rotation", 0.0, 0);
keyframe(card, "rotation", 6.0, 360);
set(card, "y", -0.28);
effect(card, "glitch", 0.6);

let name = add_title("lower_third", "王小明｜剪輯師", 2.0, 4.0);
animate_out(name, "slide_left", 0.5);

save("showcase.json");
export_video("showcase.mp4", "1080p");
print(`完成，長度 ${duration()} 秒`);
