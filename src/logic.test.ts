import { describe, expect, it } from "vitest";
import { blankTerms, cleanTerms } from "./BuyersGuide";
import { can, qs, type Session } from "./api";
import { money } from "./ui";
import { matchPhotos, type Dropped, type ImportRow } from "./pages/Import";

describe("Buyer's Guide terms", () => {
  it("drops limited-warranty details that don't apply to the chosen warranty", () => {
    const t = { ...blankTerms(), version: "as_is", dealer_warranty: "none", labor_percent: 50, parts_percent: 50, coverage: [{ system: "Engine", duration: "30 days" }], confirmed: true };
    const c = cleanTerms(t);
    expect(c.labor_percent).toBeNull();
    expect(c.parts_percent).toBeNull();
    expect(c.coverage).toEqual([]);
    expect(c.confirmed).toBe(true);
  });
  it("keeps limited-warranty details and drops empty coverage rows", () => {
    const t = { ...blankTerms(), dealer_warranty: "limited", labor_percent: 50, parts_percent: 100, coverage: [{ system: "Engine", duration: "30 days" }, { system: " ", duration: "" }] };
    const c = cleanTerms(t);
    expect([c.labor_percent, c.parts_percent]).toEqual([50, 100]);
    expect(c.coverage).toEqual([{ system: "Engine", duration: "30 days" }]);
  });
  it("starts unconfirmed with nothing chosen", () => {
    const t = blankTerms("es");
    expect([t.language, t.version, t.dealer_warranty, t.confirmed]).toEqual(["es", "", "", false]);
  });
});

describe("helpers", () => {
  it("can() reads the signed-in user's permissions", () => {
    const s = { user: { permissions: ["vehicles.view"] } } as unknown as Session;
    expect(can(s, "vehicles.view")).toBe(true);
    expect(can(s, "vehicles.costs")).toBe(false);
    expect(can(null, "vehicles.view")).toBe(false);
  });
  it("qs() skips empty values and encodes the rest", () => {
    expect(qs({ q: "a b", page: 2, empty: "", none: undefined, on: true })).toBe("?q=a+b&page=2&on=true");
    expect(qs({})).toBe("");
  });
  it("money() formats dollars and leaves blanks as a dash", () => {
    expect(money("4995")).toBe("$4,995");
    expect(money("4995.5")).toBe("$4,995.50");
    expect(money(null)).toBe("—");
  });
});

describe("import photo matching", () => {
  const row = (line: number, vin: string, stock: string, photo_files: string[] = [], action = "create"): ImportRow => ({ line, action, message: "", stock_number: stock, vin, title: "", photos: [], photo_files });
  const f = (path: string): Dropped => ({ file: new File([], path.split("/").pop()!), path });
  it("matches by folder, file name prefix or listed name, never by a number buried in a camera name", () => {
    const rows = [row(2, "1HGCM82633A004352", "SA1001"), row(3, "", "1001"), row(4, "", "", ["back.jpg", "front.jpg"]), row(5, "", "SA9", [], "skip")];
    const photos = ["SA1001-2.jpg", "Lot/1hgcm82633a004352/x.jpg", "SA1001.jpg", "IMG_1001.jpg", "1001 (1).jpg", "pics/front.jpg", "pics/back.jpg", "SA9.jpg", "SA10011.jpg"].map(f);
    const { byLine, unmatched } = matchPhotos(rows, photos);
    expect(byLine.get(2)!.map((p) => p.path)).toEqual(["Lot/1hgcm82633a004352/x.jpg", "SA1001.jpg", "SA1001-2.jpg"]);
    expect(byLine.get(3)!.map((p) => p.path)).toEqual(["1001 (1).jpg"]);
    // Listed order: back is the main photo.
    expect(byLine.get(4)!.map((p) => p.path)).toEqual(["pics/back.jpg", "pics/front.jpg"]);
    expect(byLine.has(5)).toBe(false);
    expect(unmatched.map((p) => p.path)).toEqual(["IMG_1001.jpg", "SA9.jpg", "SA10011.jpg"]);
  });
});
