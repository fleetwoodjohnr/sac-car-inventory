// Release guard: fail if dist/ is the placeholder crates/core/build.rs writes when the web app
// wasn't built, so a misordered build can't ship "The web app isn't built".
import { readFileSync } from "node:fs";
const html = readFileSync(new URL("../dist/index.html", import.meta.url), "utf8");
if (html.includes("The web app isn't built") || !html.includes("/assets/")) {
  console.error("dist/index.html is not a real web app build. Run `npm run build` before building the app.");
  process.exit(1);
}
console.log("dist/ is a real build.");
