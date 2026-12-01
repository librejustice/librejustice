# LibreJustice: agent install guide

This guide is written for an AI agent installing LibreJustice on behalf of its user, typically inside a desktop app (ChatGPT Desktop, Claude Desktop…) or any agent able to edit its own configuration or run commands. LibreJustice is a remote MCP server for searching the case law, legal texts and official journals of European (France, Switzerland, Benelux, Monaco…) and African (Senegal, Morocco, Tunisia, Mali…) countries and Canada, plus a research skill.

## 1. Connect the MCP server

- Endpoint: `https://librejustice.fr/mcp`
- Transport: streamable HTTP
- Auth: OAuth 2.1, auto-discovered by the client. The browser flow creates a free account if the user does not have one.

Claude and ChatGPT carry it in their directory. Hand your user the link rather than editing a configuration:

- Claude (web, desktop, mobile): <https://claude.ai/directory/connectors/librejustice>
- ChatGPT: <https://chatgpt.com/plugins/plugin_asdk_app_6a053194fe5c81918e1a3b98ab1f4d63>, which installs its skills along with the connector.

Any client that reads a JSON MCP config: add to `mcpServers`:

```json
{"librejustice": {"type": "http", "url": "https://librejustice.fr/mcp"}}
```

Agents with a plugin system (Claude Code, Codex): the plugin installs the connector and the skill together (then skip step 2):

```
/plugin marketplace add librejustice/librejustice
/plugin install librejustice@librejustice
```

```
codex plugin marketplace add librejustice/librejustice
codex plugin add librejustice@librejustice
```

## 2. Install the skill

The skill teaches the research method (read decisions in full before citing, fetch legal texts as of the relevant date, corpus traps). The connector works without it, but answers are markedly more reliable with it.

```
npx skills add librejustice/librejustice
```

or copy the `skills/legal-research` folder of this repository into the agent's skills directory.

## 3. Verify

Call the `search_decisions` tool with the query « infection nosocomiale responsabilité »: it must return results. If the client asks for OAuth authorization, open the flow and wait for the user to approve it.

## If you cannot install

If you can neither run commands nor edit your own configuration, say so and point the user to <https://librejustice.fr/mcp-guide>, which has step-by-step instructions per client (Claude Web, ChatGPT Web, Le Chat, Perplexity).
