import { test } from "node:test";
import assert from "node:assert/strict";
import { generateKeyPairSync, sign, randomBytes, createHash } from "node:crypto";
import { mkdtemp, mkdir, writeFile, readFile, rm } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { verifyArtifact, manifest, notesFor } from "./release-manifest.mjs";

const CHANGELOG = "# Changelog\n\n## [0.1.0] - 2026-12-03\n\n- First release\n\n## [0.0.9]\n- old\n";
const { privateKey, publicKey } = generateKeyPairSync("ed25519");
const id = randomBytes(8);
const packet = Buffer.concat([Buffer.from("Ed"), id, publicKey.export({ type: "spki", format: "der" }).subarray(-32)]);
const pub = Buffer.from(`untrusted comment: test\n${packet.toString("base64")}\n`).toString("base64");
function signature(bytes, version = "0.1.0") {
  const p = Buffer.concat([Buffer.from("ED"), id, sign(null, createHash("blake2b512").update(bytes).digest(), privateKey)]);
  const global = sign(null, Buffer.concat([p.subarray(10), Buffer.from(`test\tversion:${version}`)]), privateKey);
  return Buffer.from(`untrusted comment: test\n${p.toString("base64")}\ntrusted comment: test\tversion:${version}\n${global.toString("base64")}\n`).toString("base64");
}

test("signatures verify bytes and version, reject tampering and invalid keys", () => {
  const bytes = Buffer.from("signed update");
  verifyArtifact(bytes, signature(bytes), pub, "0.1.0");
  assert.throws(() => verifyArtifact(bytes, signature(bytes), pub, "0.1.1"), /version/);
  assert.throws(() => verifyArtifact(Buffer.from("changed"), signature(bytes), pub));
  assert.throws(() => verifyArtifact(bytes, signature(bytes), "not a key"));
});

test("manifest needs all four packages, adds fallbacks, and normalizes names", async () => {
  const root = await mkdtemp(path.join(os.tmpdir(), "sac-release-"));
  try {
    const put = async (dir, name) => {
      await mkdir(path.join(root, dir), { recursive: true });
      const file = path.join(root, dir, name);
      const bytes = Buffer.from(name);
      await writeFile(file, bytes);
      await writeFile(`${file}.sig`, signature(bytes));
    };
    await put("linux-x86_64", "Surratt Auto Inventory Manager-0.1.0-1.x86_64.rpm");
    await put("linux-x86_64", "Surratt Auto Inventory Manager_0.1.0_amd64.AppImage");
    await put("windows-x86_64", "Surratt Auto Inventory Manager_0.1.0_x64-setup.exe");
    await assert.rejects(manifest(root, "v0.1.0", "owner/repo", pub, CHANGELOG), /Incomplete/);
    await put("windows-x86_64", "Surratt Auto Inventory Manager_0.1.0_x64_en-US.msi");
    await manifest(root, "v0.1.0", "owner/repo", pub, CHANGELOG);
    const m = JSON.parse(await readFile(path.join(root, "latest.json")));
    assert.deepEqual(Object.keys(m.platforms).sort(), ["linux-x86_64", "linux-x86_64-appimage", "linux-x86_64-rpm", "windows-x86_64", "windows-x86_64-msi", "windows-x86_64-nsis"]);
    assert.equal(m.platforms["windows-x86_64"].url, m.platforms["windows-x86_64-nsis"].url);
    assert.equal(m.notes, "- First release");
    for (const e of Object.values(m.platforms)) {
      assert.match(e.url, /^https:\/\/github\.com\/owner\/repo\/releases\/download\/v0\.1\.0\/(linux|windows)-x86_64-Surratt\.Auto/);
      assert.doesNotMatch(e.url, /%20/);
    }
    assert.equal((await readFile(path.join(root, "SHA256SUMS"), "utf8")).trim().split("\n").length, 4);
    await assert.rejects(manifest(root, "not-a-tag", "owner/repo", pub, CHANGELOG));
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test("release notes come from the changelog section", () => {
  assert.equal(notesFor(CHANGELOG, "0.1.0"), "- First release");
  assert.equal(notesFor(CHANGELOG, "9.9.9"), null);
});
