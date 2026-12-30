// Flat ESLint v9 security & hygiene configuration for AG Account Switcher.
export default [
  {
    ignores: ['dist/**', 'bin/**', 'node_modules/**', 'test/**', '**/*.js'],
  },
  {
    files: ['src/**/*.ts'],
    languageOptions: {
      ecmaVersion: 2022,
      sourceType: 'module',
    },
    rules: {
      eqeqeq: ['error', 'always', { null: 'ignore' }],
      'no-var': 'error',
      'prefer-const': 'error',
      'no-eval': 'error',
      'no-implied-eval': 'error',
      'no-new-func': 'error',
      'no-restricted-syntax': [
        'error',
        {
          selector: "CallExpression[callee.name=/^(exec|execSync|spawnSync)$/]",
          message: 'Shell execution is forbidden; invoke ag-switcher-core via execFile/spawn with explicit argv.',
        },
        {
          selector: "CallExpression[callee.property.name=/^(exec|execSync|spawnSync)$/]",
          message: 'Shell execution is forbidden; invoke ag-switcher-core via execFile/spawn with explicit argv.',
        },
      ],
    },
  },
];
