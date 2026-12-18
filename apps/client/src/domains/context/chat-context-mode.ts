import { context, type Signal } from "nsh";

export const ChatContextMode = context<Signal<boolean> | null>(null);
