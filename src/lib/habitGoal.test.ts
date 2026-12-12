import { describe, expect, it } from "vitest";
import { goalStatus, targetCount } from "./habitGoal";

describe("Цель по числу покупок", () => {
  it("допускает ноль и требует меньше покупок, чем за предыдущие 28 дней", () => {
    expect(targetCount("0", 8)).toBe(0);
    expect(targetCount("6", 8)).toBe(6);
    expect(targetCount("0", 0)).toBeNull();
    for (const bad of ["", "8", "9", "2.5", "-1", "1e0"]) {
      expect(targetCount(bad, 8)).toBeNull();
    }
  });

  it("отличает неполные данные, досрочное завершение и проверенный результат", () => {
    expect(goalStatus({ available: true, state: "active", met: null })).toBe("Цель на 4 недели");
    expect(goalStatus({ available: true, state: "finished", met: null })).toContain("неизвестен");
    expect(goalStatus({ available: false, state: "finished", met: null })).toContain("недоступна");
    expect(goalStatus({ available: true, state: "stopped", met: null })).toContain("досрочно");
    expect(goalStatus({ available: true, state: "finished", met: true })).toContain("достигнута");
    expect(goalStatus({ available: true, state: "finished", met: false })).toContain("больше");
  });
});
