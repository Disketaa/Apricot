import js from "@eslint/js";
import prettierConfig from "eslint-config-prettier";
import simpleImportSort from "eslint-plugin-simple-import-sort";
import tseslint from "typescript-eslint";

export default tseslint.config(
  { ignores: ["dist", "src-tauri", "node_modules"] },
  {
    extends: [js.configs.recommended, ...tseslint.configs.recommended, prettierConfig],
    files: ["**/*.{ts,tsx}"],
    plugins: {
      "simple-import-sort": simpleImportSort,
      apricot: {
        rules: {
          "english-comments": {
            meta: { type: "problem", schema: [] },
            create(context) {
              return {
                Program() {
                  for (const comment of context.sourceCode.getAllComments()) {
                    if (/[Ѐ-ӿԀ-ԯꙀ-ꙟ]/.test(comment.value)) {
                      context.report({
                        loc: comment.loc,
                        message:
                          "English-only comments required: non-English comment text is not allowed.",
                      });
                    }
                  }
                },
              };
            },
          },
        },
      },
    },
  },
  {
    files: ["src/features/**/*.{ts,tsx}"],
    rules: {
      "no-restricted-syntax": [
        "error",
        {
          selector: "JSXOpeningElement[name.name=/^(input|button|select|textarea)$/]",
          message: "Use a primitive from @shared/ui.",
        },
      ],
    },
  },
  {
    rules: {
      "apricot/english-comments": "error",
      "@typescript-eslint/no-explicit-any": "error",
      "simple-import-sort/imports": "error",
      "simple-import-sort/exports": "error",
      "@typescript-eslint/no-unused-vars": [
        "error",
        { argsIgnorePattern: "^_", varsIgnorePattern: "^_" },
      ],
    },
  }
);
