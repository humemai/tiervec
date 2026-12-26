# Limits

- One machine and one data set (768 numbers per vector, cosine distance). Other data and dimensions can order the libraries differently.
- No tuning. A library with better settings for this work would do better than shown.
- Default settings differ in how much they spend on the build, so load time and recall are not independent.
- One process, one writer. Search while other threads write is not part of these tables, so a library whose searches go on while its writes wait gets no credit for it.
- The data is in memory before a run starts. Behavior with cold disks is not measured.
- At 1,000,000 vectors the sliding window replaces only a little more than half of the collection (0.57, against 3.07 at 100,000), so it says less about very long use.
- Runs share the machine, so small differences mean little.
- The adapters, including the clean-up rules where a library has none, are part of what is measured.
