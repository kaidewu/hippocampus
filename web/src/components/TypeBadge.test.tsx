import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { NODE_TYPES, typeFamily, typeLabel } from "../lib/nodeTypes";
import { TypeBadge } from "./TypeBadge";

describe("TypeBadge", () => {
  it.each(NODE_TYPES)("shows %s as text with a decorative swatch", (type) => {
    const { container } = render(<TypeBadge type={type} />);
    expect(screen.getByText(typeLabel(type))).toBeInTheDocument();
    const swatch = container.querySelector(".type-swatch");
    expect(swatch).toHaveAttribute("aria-hidden", "true");
    expect(swatch).toHaveClass(`family-${typeFamily(type)}`);
  });
});
