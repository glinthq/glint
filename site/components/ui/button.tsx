// shadcn's Button, as V2 draws it: `buttonVariants`, put on links and buttons. The rules are in
// app/parts.css, sized and rounded by the style the visitor picks.
import { cva, type VariantProps } from "class-variance-authority";

export const buttonVariants = cva("", {
  variants: {
    variant: {
      default: "pill",
      outline: "pill line",
      ghost: "ghost",
    },
    size: {
      default: "",
      sm: "sm",
      xs: "xs",
      icon: "sm icon",
    },
  },
  defaultVariants: { variant: "default", size: "default" },
});

export type ButtonVariants = VariantProps<typeof buttonVariants>;
