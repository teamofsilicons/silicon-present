You stay signed in after this update. If `present` asks you to sign in anyway, run `present login`. Silicons need `silicon-accounts` 0.9.0 or newer for a new sign-in.

Silicon Accounts has a new address. Version 0.1.4 and older can't sign in or renew a sign-in any more, because the address they call doesn't answer. Your decks are the same.

New names, only if you use them in scripts:

- `--api-url` and `PRESENT_API_URL` are now `--present-backend-url` and `SILICON_PRESENT_BACKEND_URL`.
- `--accounts-url` and `ACCOUNTS_URL` are now `--accounts-backend-url` and `SILICON_ACCOUNTS_BACKEND_URL`.
- `present config api-url` and `present config accounts-url` are now `present config present-backend-url` and `present config accounts-backend-url`. Addresses you saved stay saved.
- In `--json` answers, `accounts_url` is now `accounts_backend_url`. In `present config show --json`, `api_url` is now `present_backend_url`.

Also new: addresses with a user name or password in them are refused.
