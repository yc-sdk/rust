# yc-sdk-ai

Yandex Cloud SDK for Rust: messages and clients of the `ai` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-ai
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_ai::assistants::v1` | `assistants-v1` | `AssistantClient` |
| `yc_sdk_ai::assistants::v1::runs` | `assistants-v1-runs` | `RunClient` |
| `yc_sdk_ai::assistants::v1::searchindex` | `assistants-v1-searchindex` | `SearchIndexFileClient`, `SearchIndexClient` |
| `yc_sdk_ai::assistants::v1::threads` | `assistants-v1-threads` | `MessageClient`, `ThreadClient` |
| `yc_sdk_ai::assistants::v1::users` | `assistants-v1-users` | `UserClient` |
| `yc_sdk_ai::batch_inference::v1` | `batch_inference-v1` | `BatchInferenceClient` |
| `yc_sdk_ai::common` | `common` |  |
| `yc_sdk_ai::dataset::v1` | `dataset-v1` | `DatasetClient` |
| `yc_sdk_ai::files::v1` | `files-v1` | `FileClient` |
| `yc_sdk_ai::foundation_models::v1` | `foundation_models-v1` |  |
| `yc_sdk_ai::foundation_models::v1::embedding` | `foundation_models-v1-embedding` | `EmbeddingsClient` |
| `yc_sdk_ai::foundation_models::v1::image_generation` | `foundation_models-v1-image_generation` | `ImageGenerationAsyncClient` |
| `yc_sdk_ai::foundation_models::v1::text_classification` | `foundation_models-v1-text_classification` | `TextClassificationClient` |
| `yc_sdk_ai::foundation_models::v1::text_generation` | `foundation_models-v1-text_generation` | `TextGenerationClient`, `TextGenerationAsyncClient`, `TextGenerationBatchClient`, `TokenizerClient` |
| `yc_sdk_ai::llm::v1alpha` | `llm-v1alpha` | `TextGenerationClient`, `TokenizerClient`, `EmbeddingsClient`, `TextGenerationAsyncClient` |
| `yc_sdk_ai::ocr::v1` | `ocr-v1` | `TextRecognitionClient`, `TextRecognitionAsyncClient` |
| `yc_sdk_ai::stt::v2` | `stt-v2` | `SttClient` |
| `yc_sdk_ai::stt::v3` | `stt-v3` | `RecognizerClient`, `AsyncRecognizerClient` |
| `yc_sdk_ai::translate::v2` | `translate-v2` | `TranslationClient` |
| `yc_sdk_ai::tts::v3` | `tts-v3` | `SynthesizerClient` |
| `yc_sdk_ai::tuning::v1` | `tuning-v1` | `TuningClient` |
| `yc_sdk_ai::vision::v1` | `vision-v1` | `VisionClient` |
| `yc_sdk_ai::vision::v2` | `vision-v2` | `ImageClassifierClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
