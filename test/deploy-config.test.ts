import { describe, expect, it } from "vitest";
import { deployConfig } from "../deploy/config.ts";

describe("deployConfig", () => {
  it("defaults to a plain workers.dev stack", () => {
    const config = deployConfig({});
    expect(config.name).toBe("telos");
    expect(config.placement).toEqual({});
  });

  it("claims the project host and route in prod", () => {
    const config = deployConfig({
      PROJECT_NAME: "telos",
      STAGE: "prod",
      PROJECT_HOST: "telos.just-be.dev",
      PROJECT_ZONE: "just-be.dev",
      BASE_PATH: "/",
    });
    expect(config.placement).toEqual({
      name: "telos",
      domain: "telos.just-be.dev",
      routes: [{ pattern: "telos.just-be.dev/*", zoneName: "just-be.dev" }],
    });
  });

  it("derives the host from the project and zone when none is given", () => {
    const config = deployConfig({ PROJECT_NAME: "plato", STAGE: "prod" });
    expect(config.placement.domain).toBe("plato.just-be.dev");
  });

  it("gives branch previews their own Worker and no domain", () => {
    const config = deployConfig({ PROJECT_NAME: "telos", STAGE: "b-fix-1a2b3c" });
    expect(config.placement).toEqual({ name: "telos-b-fix-1a2b3c" });
  });

  it("treats blank variables as unset", () => {
    expect(deployConfig({ PROJECT_NAME: "  ", STAGE: "" })).toEqual({
      name: "telos",
      placement: {},
    });
  });
});
