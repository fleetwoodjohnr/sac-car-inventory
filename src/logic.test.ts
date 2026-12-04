import { describe, expect, it } from "vitest";
import { blankTerms, cleanTerms } from "./BuyersGuide";
import { can, qs, type Session } from "./api";
import { money } from "./ui";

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
