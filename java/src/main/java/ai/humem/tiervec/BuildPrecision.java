package ai.humem.tiervec;

/**
 * The precision of the vectors that graph construction reads when it picks neighbours (issue #642). {@code FP32}, the default, reads the fp32
 * vectors, as before. {@code FP16} reads a copy rounded to fp16 and widens it per distance; {@code SQ8} reads the SQ8 codes and needs
 * {@link GraphIndex.Params#sq8()}. The stored vectors, the codes, the sealed layout and the segment format do not change with it.
 */
public enum BuildPrecision {
    FP32,
    FP16,
    SQ8
}
