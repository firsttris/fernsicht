import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { FileStep } from "../lib/bindings/FileStep";
import { SentFile } from "./session-file";

const show = (state: FileStep, done = 0, size = 400, incoming = false) =>
  render(<SentFile file={{ name: "Foto.jpg", size, done, state, incoming }} host="zentrale" />);

describe("A file for the host", () => {
  it("shows how far it is", () => {
    show("moving", 100);
    expect(screen.getByRole("progressbar", { name: "„Foto.jpg“ wird gesendet" })).toHaveValue(25);
  });

  it("has a size of nothing without dividing by it", () => {
    show("moving", 0, 0);
    expect(screen.getByRole("progressbar")).toHaveValue(0);
  });

  it("says where it went", () => {
    show("done", 400);
    expect(screen.getByRole("status")).toHaveTextContent(
      "„Foto.jpg“ liegt auf „zentrale“ im Download-Ordner.",
    );
  });

  it("tells the host's files from those sent there", () => {
    show("done", 400, 400, true);
    expect(screen.getByRole("status")).toHaveTextContent(
      "„Foto.jpg“ von „zentrale“ liegt hier im Download-Ordner.",
    );
  });

  it("says why it did not go", () => {
    show("refused");
    expect(screen.getByRole("alert")).toHaveTextContent("keine Dateien an");
  });
});
