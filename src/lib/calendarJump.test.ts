import { afterEach, describe, expect, it } from "vitest";
import { useUi } from "./store";

describe("переход с платежа в календарь", () => {
  afterEach(() => useUi.setState(useUi.getInitialState(), true));

  it("выбирает конкретную дату и сбрасывает её при входе через меню", () => {
    const ui = useUi.getState();
    ui.openCalendarDay("2027-01-02");
    expect(useUi.getState()).toMatchObject({ section: "calendar", calendarJump: "2027-01-02", visit: ui.visit + 1 });
    ui.go("calendar");
    expect(useUi.getState().calendarJump).toBeNull();
    ui.openCalendarDay("2027-01-03");
    ui.go("home");
    expect(useUi.getState().calendarJump).toBeNull();
  });
});
