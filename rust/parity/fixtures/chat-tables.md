## Build report

- Run the checks locally.
- Compare the two configurations.

```sh
cargo test --lib
```

| Mode | Result | Notes |
| --- | --- | --- |
| Debug | **Passed** | All unit tests completed successfully, including the cases for loading a chat after a reconnect. |
| Release | `pending` | Waiting for the second build to finish before publishing the report. |
| Previous |

| Component | First observation | Second observation | Next step |
| --- | --- | --- | --- |
| Desktop application build | The local cache was empty on the first run. | The second run reused the compiled dependencies. | Compare the time spent linking each executable. |
| Background service build | The service started without any stored state. | A saved session reopened with its attachments. | Confirm that each message appears once. |
