// 把 tauri-ui/ 下的前端静态文件（index.html、style.css、js/）同步到 tauri-ui/dist/。
// 原因：前端源文件与 src-tauri/、verify/ 同级都放在 tauri-ui/ 根下；若把 frontendDist 直接指向 ".."
// 会让 Tauri 资产嵌入器把 src-tauri/target 编译产物和 verify 截图一起打包进二进制。
// 因此 tauri.conf.json 的 frontendDist 指向干净的 "../dist"，由本脚本在 cargo build / tauri CLI 前同步。
import { cpSync, mkdirSync, rmSync } from 'node:fs';
import { resolve, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(fileURLToPath(new URL('..', import.meta.url)));
const out = join(root, 'dist');

rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
for (const item of ['index.html', 'style.css']) {
  cpSync(join(root, item), join(out, item));
}
cpSync(join(root, 'js'), join(out, 'js'), { recursive: true });
console.log(`staged frontend -> ${out}`);
