# 0019 — Vision model through ViLao for artwork matching

Status: accepted, 2026-12-14. Supersedes [0018](0018-optional-local-vision-model.md).

The user dropped local Ollama and bought models on ViLao (`https://api.vilao.ai/v1`,
OpenAI-compatible, prepaid per token).

- Pictures of products and artworks, including customer names printed on them, leave the computer
  and pass through ViLao, a marketplace whose privacy policy does not mention prompts or images.
  The user accepted this.
- The API key is kept in the OS keychain, never in the config file, and is never read back by the
  window. The base URL is fixed, HTTPS only, redirects are not followed.
- Unchanged from 0018: opt-in, packaging codes untouched, every answer cached per model so it is
  paid for once.
- Automatic assignment and upload run on the answers (changed 2026-12-14 at the user's request): a
  match needs a reported confidence of at least 0.9 and, for artwork with names or other distinctive
  lettering, the same lettering read on the product. The accepted risk is a wrong upload when the
  model misreads or misjudges; the threshold has not been measured.
- The computer runs no recognition of artwork at all: the XFeat/LighterGlue models, artwork OCR,
  local matching and background removal were removed on 2026-12-14. It only downloads pictures,
  makes thumbnails and takes one frame per video with FFmpeg. (Packaging labels: see the update below.)
- Several media per question, in the order they were sent so an album stays together: at most 30
  product pictures (a video counts as 1 picture) and 16 designs. The model answers per product, so
  one album may hold different designs; a product number missing or given twice is not saved and is
  asked again. ViLao charges a minimum per call, so fewer, fuller calls cost less. The trade-off is
  that the model may mix up look-alike pictures.
- Up to 3 calls are in flight at once; every answer is still saved as soon as its group returns.
- Each media keeps the 6 designs closest to the lettering and subject words the model read in it
  (each picture is read once, up to 30 per call). A design left out of that list may
  never be seen for that media. With 6 designs or fewer, media are not read first.
- Matching waits until 30 media are waiting, the first has waited 10 minutes, or the user presses
  "Hỏi AI ngay"; new designs are not read before that either. The trade-off is that a suggestion
  can be up to 10 minutes late.
- Without AI there is no matching and no automatic upload; the user assigns files by hand.
- 429 and 5xx are retried twice. A run stops after 3 unusable answers with none usable, so a model
  that cannot read pictures does not drain the balance.

Seen with a real key: image input as an OpenAI `image_url` data URL works (one comparison, 2974
input and 372 output tokens, 13 s). Not measured: accuracy, in particular for two designs from the
same template with different names, and cost over a real run.

## Update 2026-12-14: packaging order codes

ViLao is also the only reader of order codes on packaging photos. The PP-OCRv6 models, RTen and their CI steps were removed to make the app lighter. This supersedes "packaging codes untouched" above.

- Label photos, which may show the customer name and address, are sent to ViLao.
- Reading codes needs AI switched on, a network and account balance. Without them photos wait; a code can still be typed by hand.
- Accuracy on real labels is not measured.
