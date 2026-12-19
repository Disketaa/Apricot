# src-tauri/android-tools/AGENTS.md — helper JAR (`apricot-ui.jar`)

Exact build commands are in `README.md` in this folder. The rules below cover the steps that people get wrong. The root `AGENTS.md` and `src-tauri/AGENTS.md` still apply.

## Rebuild checklist (do every step, in this order)

1. Compile with `javac --release 8`. D8 8.3.37 cannot read class files from newer JDKs and fails with `Unsupported class file major version`.
2. Pass every compiled class to D8 explicitly. That includes helper classes defined inside another `.java` file (for example `DemandTracker.class`) and anonymous classes (for example `ApricotDisplay$1.class`). Build the class list from the compile output folder instead of typing names by hand.
3. After the rebuild, verify that each new class is present in `classes.dex` (use any dex lister, for example `dexdump` from Android build-tools).
4. The D8/R8 jar lives at `%TEMP%\r8-8.3.37.jar` and can disappear. When it is missing, download r8 8.3.37 from Google's Maven (commands in `README.md`). No package manager provides it.

## Why step 2 matters

A class missing from the D8 list compiles fine and the JAR builds fine. The device then crashes with `NoClassDefFoundError` at process start. You only see `Timed out connecting to ImageReader display` about 10 seconds later. When you see that timeout, check the D8 class list first.

## Device-side code

- Hidden Android APIs are called through reflection. Cache every `Method` lookup in the `METHODS` map.
- Keep helper classes package-private inside the same `.java` file. They still compile to separate `.class` files, so each one must be in the D8 list.
