# Connect Sleeveleaf to your agent

[Back to the README](../README.md) · [MCP tool reference](mcp-reference.md)

MCP lets your agent search your collection, add copies, organize storage,
and manage decks. Choose a client you trust. When the agent saves a change,
Sleeveleaf applies it without a separate confirmation dialog.

## Add Sleeveleaf to your agent runner

Open **MCP servers** in the app that runs your agent. Choose one connection
on the same computer as your collection.

| If the client asks for… | Choose | Token | Keep the desktop window open? |
| --- | --- | --- | --- |
| A command and arguments | [stdio](#connect-with-a-command) | None | No |
| A server URL | [Streamable HTTP](#connect-over-http-uses-a-token) | Copy from Sleeveleaf | Yes |

See the [Codex example](#codex-example) or [test a custom runner with Python](#if-you-wrote-the-runner-yourself).
Once connected, [try a read-only request](#try-a-request).

### Connect with a command

Your client launches Sleeveleaf in the background under your account.
Use the name `sleeveleaf`, the full path to the executable as **Command**,
and `--mcp` as its only **Argument**. Use the executable AppImage on Linux,
or `/Applications/Sleeveleaf.app/Contents/MacOS/sleeveleaf` on macOS if that
is where you installed it. If you built it from source with
`cargo build --locked`, use the full path to `target/debug/sleeveleaf`
(`target/debug/sleeveleaf.exe` on Windows).

If your runner uses an `mcpServers` JSON config, add the `sleeveleaf` entry
below to that object. Use your actual path and keep any existing entries.

```json
{
  "mcpServers": {
    "sleeveleaf": {
      "command": "/absolute/path/to/sleeveleaf",
      "args": ["--mcp"]
    }
  }
}
```

Reload the runner or start a new agent session. Check that `search_cards`
appears in its list of tools, then [try a request](#try-a-request). The
config file name and top-level key depend on the runner. For example, in
Claude Desktop use **Settings → Developer → Edit Config**.
[Claude Desktop's local MCP setup](https://modelcontextprotocol.io/docs/develop/connect-local-servers)

### Codex example

1. In Codex, open **Settings → MCP servers → Add server**.
2. Name it `sleeveleaf` and select **STDIO**.
3. Enter the full executable path as **Command** and `--mcp` as its own argument.
4. Save, select **Restart**, and type `/mcp` in a new chat to check that
   `sleeveleaf` is connected.

If you use Codex in a terminal, register the same executable with
`codex mcp add sleeveleaf -- /absolute/path/to/sleeveleaf --mcp`.
If you've cloned this repository, you can copy and run these two commands
from the repository root on Linux or macOS instead.

```sh
cargo build --locked
codex mcp add sleeveleaf -- "$PWD/target/debug/sleeveleaf" --mcp
```

[Official Codex setup instructions](https://learn.chatgpt.com/docs/extend/mcp?surface=desktop)

## Connect over HTTP (uses a token)

Leave the Sleeveleaf window open while you use HTTP. Only clients on
the same computer can connect.

1. In **Sleeveleaf → Settings → Agent access (MCP)**, turn on
   **Enable local HTTP server**. Keep port `8765` unless it's already in use.
   If you change it, choose **Apply port**.
2. Click **Copy URL** and paste it into your client's **Streamable HTTP**
   server URL field. The default is `http://127.0.0.1:8765/mcp`.
3. Click **Copy token**. Sleeveleaf generates this token the first time you
   enable HTTP and saves it on your computer. Paste it into the client's
   **Bearer token** field. If it only offers custom headers, set
   `Authorization` to `Bearer <copied token>`, replacing the placeholder
   with the actual token. Keep it out of chats and shared config files.

If you get **401 Unauthorized**, check that the client has the token copied
from Sleeveleaf. If it can't connect at all, make sure the app is still open,
HTTP is enabled, and the configured URL matches **Copy URL**.

### Use HTTP with the Codex CLI

On Linux or macOS, register the URL and tell Codex where to read the token.
This example uses the default URL and a different server name so it doesn't
replace a STDIO entry named `sleeveleaf`. Register just one connection if you
don't need both.

```sh
codex mcp add sleeveleaf-http --url http://127.0.0.1:8765/mcp --bearer-token-env-var SLEEVELEAF_MCP_TOKEN
```

In Bash or Zsh, run the snippet below whenever you start a new terminal for
this connection. When prompted, paste the token from **Copy token** and
press Enter. The token won't be echoed. It is passed to the Codex process
instead of going into the command or its configuration file.

```sh
printf 'Paste the Sleeveleaf token and press Enter: '
read -rs SLEEVELEAF_MCP_TOKEN
printf '\n'
export SLEEVELEAF_MCP_TOKEN
codex
```

## Try a request

Start with something read-only. Add a card in Sleeveleaf first if your
collection is empty.

> Use Sleeveleaf to show me the last five cards I added across all sets.
> Include the set, language, finish, and how many copies I own.

> Which German foils in my collection have “draw a card” in their rules?

`search_cards` takes an `oracle_text` phrase, for example
`{"collection": true, "oracle_text": "draw a card", "language": "de", "foils_only": true}`.
It checks cached English Oracle rules on each face offline. Use `deck` for a
named deck or `set` with `"scope": "owned"` for the owned cards in a set album.

For a photo or a stack, you can ask for a preview before saving.

> Use these photos to identify the cards. Show me the exact versions, languages,
> finishes, and quantities you'd add. Ask me about anything unclear and wait
> for my confirmation before saving.

## Organize binder pages from photos

Attach your photos in a chat that supports images and tell the agent where
the cards are stored.

> I moved the cards on this page to Blue binder, page 4. Record the location
> and add any copies missing from my collection.

The agent reads the set, collector number, language, and finish. It asks for
clarification if a card can't be identified. On save, Sleeveleaf compares how
many copies of each variant are visible with how many you already own. If you
own two and the photo shows one, it sets the location for both. If the photo
shows three, it adds one. If some copies are newly acquired, tell the agent
which ones to add on top of your existing copies. You can ask for a preview
first, or later ask it to find everything in a particular binder or box.

## Why there are different ways to add a card

The agent chooses the tool based on what it knows about your cards.

- **Your photos or stack show the set codes and collector numbers.**
  `add_cards_by_number` takes the codes, numbers, languages, finishes, and
  quantities in one call, even across sets. Sleeveleaf uses saved references
  first and loads missing ones when needed. It saves the whole batch or
  reports only the rows that need attention without adding anything. Tokens
  with only an English catalog reference still keep their actual language.
  Include confirmed cards that are missing from the catalog in `manual_entries`
  of the same request. Ask for a preview to see the matches before saving.
- **You know the name but can't read the set code or collector number.**
  `find_printings` looks up the card on Scryfall without saving anything.
  Once you know which version you have, `add_printing` records it and the
  number of copies you own. It doesn't download the rest of the set. Here a
  *printing* is a specific version of a card, like the German version of
  collector number 47 in a particular set.
- **You already have printing IDs from one saved set.** `add_cards` can
  record those exact versions without going online.
- **The catalog doesn't have your version, or you're offline and it's not
  saved yet.** `add_manual_cards` records the details you know without
  requiring a catalog match. Don't guess the set or collector number.
- **You already have a Sleeveleaf CSV.** `import_collection_csv` imports it
  as a batch. It adds copies rather than replacing your inventory.

For searches, “my cards across all sets” is different from “the cards in
this set.” The first lists only copies you own. The second can also show
cards from the saved set list that you're missing.

The agent can check a saved price for a particular finish, but it doesn't
download a new price list. For updates, use **Refresh price** in the
desktop app. See the [MCP tool reference](mcp-reference.md) for arguments
and response fields.

## If you wrote the runner yourself

Use an MCP client in the runner. After connecting, give the model the
server's instructions from `initialize` and the tool names, descriptions,
and input schemas from `tools/list`. When the model asks to use a tool,
call it over that session and return the result to the model.

To check the connection before wiring it into the model, save this as
`check_sleeveleaf.py`. It lists the tools and reads up to five entries from
your collection. Open Sleeveleaf once and add a card first if the
collection hasn't been created.

```python
import asyncio
import json
import os
import sys

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client


async def main():
    # Keep the same data location as the app if you set XDG_DATA_HOME.
    data_home = os.environ.get("XDG_DATA_HOME")
    server = StdioServerParameters(
        command=sys.argv[1],
        args=["--mcp"],
        env={"XDG_DATA_HOME": data_home} if data_home else None,
    )
    async with stdio_client(server) as (read, write):
        async with ClientSession(read, write) as session:
            await session.initialize()
            tools = await session.list_tools()
            print("Tools:", ", ".join(tool.name for tool in tools.tools))
            result = await session.call_tool(
                "search_cards", {"collection": True, "limit": 5}
            )
            if result.isError:
                raise SystemExit(result.content)
            print(json.dumps(result.structuredContent, indent=2))


asyncio.run(main())
```

Install the Python MCP SDK in your Python environment with
`python -m pip install "mcp>=1,<2"`, then run the script.
[Python MCP SDK](https://pypi.org/project/mcp/)

```sh
python check_sleeveleaf.py /absolute/path/to/sleeveleaf
```
