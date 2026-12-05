// End-to-end walk through the real UI against a real server with a throwaway data folder.
// Usage: npm run e2e [-- path/to/sac-inventory]   (default: target/debug/sac-inventory)
// Screenshots go to e2e/out/. Needs: npx playwright install chromium
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { chromium } from "playwright";

const root = path.resolve(import.meta.dirname, "..");
const bin = path.resolve(process.argv[2] ?? path.join(root, "target/debug/sac-inventory" + (process.platform === "win32" ? ".exe" : "")));
const data = fs.mkdtempSync(path.join(os.tmpdir(), "sac-e2e-"));
const out = path.join(root, "e2e/out");
fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });
const port = 17000 + Math.floor(Math.random() * 1000);
const B = `http://127.0.0.1:${port}`;
const server = spawn(bin, ["--headless"], { env: { ...process.env, SAC_DATA_DIR: data, SAC_PORT: String(port), SAC_SECRET_STORE: "memory" }, stdio: "inherit" });

const errors = [];
let browser;
try {
  for (let i = 0; ; i++) {
    try {
      if ((await fetch(B + "/api/setup")).ok) break;
    } catch {}
    if (i > 100) throw new Error("server didn't start");
    await new Promise((r) => setTimeout(r, 200));
  }
  browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
  const watch = (p, tag) => {
    p.on("pageerror", (e) => errors.push(`${tag} ${e.message}`));
    // 401 = the first "am I signed in?" check; 422 = no desktop shell to open PDFs (falls back to download).
    p.on("console", (m) => m.type() === "error" && !/status of (401|422)/.test(m.text()) && errors.push(`${tag} ${m.text()}`));
  };
  watch(page, "desktop");
  const shot = (p, n) => p.screenshot({ path: path.join(out, `${n}.png`) });

  // First run
  await page.goto(B);
  await page.getByLabel("Your name").fill("Test Admin");
  await page.getByLabel("Username").fill("admin");
  await page.getByLabel("Password", { exact: true }).fill("correct-horse-1");
  await page.getByLabel("Password again").fill("correct-horse-1");
  await page.getByRole("button", { name: "Create and continue" }).click();
  await page.getByLabel("Dealership name").fill("Example Motors (test)");
  await page.getByLabel("Street address").fill("1 Test St");
  await page.getByRole("button", { name: "Save dealership" }).click();
  await page.getByText("Let phones and other computers").waitFor();
  await page.getByRole("button", { name: "Next", exact: true }).click();
  await page.getByText("Google Cloud sign-in app").waitFor();
  await page.getByRole("button", { name: "Next", exact: true }).click();
  await page.getByRole("button", { name: "Start using the app" }).click();
  await page.getByRole("heading", { name: "Dashboard" }).waitFor();
  await shot(page, "01-dashboard");

  // Add a vehicle by hand
  await page.goto(B + "/vehicles/new");
  await page.getByRole("button", { name: /Add without decoding/ }).click();
  await page.getByText("Vehicle details").waitFor();
  await page.getByLabel("VIN", { exact: true }).fill("1HGCM82633A004352");
  await page.getByLabel("Make").fill("Honda");
  await page.getByLabel("Model").fill("Accord");
  await page.getByLabel("Year").fill("2003");
  await page.getByLabel("Asking price").fill("4995");
  await page.getByRole("button", { name: "Save changes" }).click();
  await page.getByText("Saved", { exact: true }).waitFor();

  // Buyer's Guide: confirm terms, save; without the desktop shell it downloads
  await page.getByLabel("Form version").selectOption("as_is");
  await page.getByLabel("Dealer warranty").selectOption("none");
  await page.getByText("I confirm these warranty terms").click();
  const dl = page.waitForEvent("download");
  await page.getByRole("button", { name: "Save and open" }).click();
  await (await dl).saveAs(path.join(out, "buyers-guide.pdf"));
  await shot(page, "02-vehicle");

  // Photo
  await page.locator("input[type=file][multiple]").last().setInputFiles(path.join(root, "crates/core/tests/fixtures/scan/vin-plate.jpg"));
  await page.getByText(/1 photo added/).waitFor({ timeout: 30000 });

  // Import the template CSV (same VIN: update it)
  await page.goto(B + "/settings/import");
  await page.locator("input[type=file]").setInputFiles(path.join(root, "templates/inventory-template.csv"));
  await page.getByLabel("Already in inventory").selectOption("update");
  await page.getByRole("button", { name: "Preview" }).click();
  await page.getByText("1 update").waitFor();
  // Live updates with no id ("the list changed", "Google connected") must reach the page too.
  await page.evaluate(
    () =>
      new Promise((ok) => {
        const es = new EventSource("/api/events");
        window.__live = [];
        es.addEventListener("vehicles", (e) => window.__live.push(e.data));
        es.onopen = ok;
      }),
  );
  await page.getByRole("button", { name: "Import", exact: true }).click();
  await page.getByText(/Imported:/).waitFor();
  await page.waitForFunction(() => window.__live.includes("-"), null, { timeout: 10000 });

  // Every page renders
  for (const p of ["/inventory", "/sync", "/vin", "/documents", "/activity", "/backups", "/settings/network", "/settings/google", "/settings/users", "/settings/diagnostics"]) {
    await page.goto(B + p);
    await page.locator("main h1").first().waitFor();
    await shot(page, "10" + p.replaceAll("/", "_"));
  }

  // Sell it
  await page.goto(B + "/inventory");
  await page.getByRole("link", { name: /2003 Honda Accord/ }).first().click();
  await page.getByRole("button", { name: "Mark sold" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Mark sold" }).click();
  await page.getByText(/Marked sold/).waitFor();

  // An employee on a phone: no cost figures
  await page.goto(B + "/settings/users");
  await page.getByRole("button", { name: "Add user" }).click();
  const dlg = page.getByRole("dialog");
  await dlg.getByLabel("Username").fill("emp");
  await dlg.getByLabel("Name", { exact: true }).fill("Employee One");
  await dlg.getByLabel("Password", { exact: true }).fill("employee-pass-1");
  await dlg.getByText("They must choose").click();
  await dlg.getByRole("button", { name: "Save" }).click();
  await page.getByRole("cell", { name: "Employee One" }).waitFor();
  const phone = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });
  const p2 = await phone.newPage();
  watch(p2, "phone");
  await p2.goto(B);
  await p2.getByLabel("Username").fill("emp");
  await p2.getByLabel("Password", { exact: true }).fill("employee-pass-1");
  await p2.getByRole("button", { name: "Sign in" }).click();
  await p2.getByRole("heading", { name: "Dashboard" }).waitFor();
  if (await p2.getByText("Invested (on lot)").count()) throw new Error("employee can see costs");
  await p2.goto(B + "/sold");
  await p2.getByRole("link", { name: /2003 Honda/ }).first().click();
  await p2.getByText("Costs and notes are visible to managers only.").waitFor();
  await shot(p2, "20-phone-vehicle");

  if (errors.length) throw new Error("Browser errors:\n" + errors.join("\n"));
  console.log(`e2e passed; screenshots in ${out}`);
} finally {
  await browser?.close();
  server.kill();
  fs.rmSync(data, { recursive: true, force: true });
}
