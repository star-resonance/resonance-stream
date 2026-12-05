# metadata/

What the app reads about the translation model and the custom dictionary, as **sources**. They are
not read by the app from here: the `metadata.yml` workflow (a pushed tag `metadata-v<N>`) turns them into
signed files on the generated `metadata` branch, and the app fetches and verifies those, so it can tell
them from anything an attacker could serve. See `docs/decisions.md` D-28.

| file | what | edited by |
|---|---|---|
| `metadata.json` | the model (version, URL, SHA-256, notes) and the dictionary's version and date | Kade |
| `custom_dict.json` | the custom dictionary: `{ "category": { "ja": "ko" } }` | Kade |

The model has two entries in `metadata.json`, by the prompt the app sends (D-37):

| key | read by | what |
|---|---|---|
| `model` | 0.6.2-0.6.6 (they drop keys they do not know) | TranslateGemma 1.1.0. **Frozen**: those copies prompt the model as Gemma, so this entry stays as it is while they are in use |
| `model_hy` | the app from the version that sends Hy-MT3's prompt | the fine-tuned Hy-MT3-1.8B (2.0.0 and later). That app installs this entry and refuses a file without it; the workflow refuses a source without it |

The published `metadata.json` also has a `revision` (the number in the tag `metadata-v<N>`) and the
dictionary's `sha256`, both added when it is signed; never write them here.

Publishing: change the files in a pull request, merge it, then push the tag `metadata-v<N>` (N one
higher than the last) on that commit of `main`. Nothing is published, or signed, by a merge alone.
