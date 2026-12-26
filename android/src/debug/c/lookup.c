// ONNX Runtime custom op for the optional, pre-fused Android fish models.
#include <arm_neon.h>
#include <onnxruntime_c_api.h>
#include <pthread.h>

#define TRY(call) do { OrtStatus *error = (call); if (error) return error; } while (0)
enum { CHUNK = 32768 };

typedef struct {
    const uint8_t *src, *table;
    uint8_t *dst;
    size_t count;
} Lookup;

// Each TBL/TBX can address 64 bytes. Subtracting 64 wraps previously
// handled indices out of range, where TBX preserves the earlier result.
static void lookup(void *data, size_t chunk) {
    const Lookup *v = data;
    size_t i = chunk * CHUNK;
    const size_t end = v->count - i < CHUNK ? v->count : i + CHUNK;
    const uint8x16x4_t a = vld1q_u8_x4(v->table);
    const uint8x16x4_t b = vld1q_u8_x4(v->table + 64);
    const uint8x16x4_t c = vld1q_u8_x4(v->table + 128);
    const uint8x16x4_t d = vld1q_u8_x4(v->table + 192);
    const uint8x16_t step = vdupq_n_u8(64);
    for (; end - i >= 16; i += 16) {
        uint8x16_t x = vld1q_u8(v->src + i);
        uint8x16_t y = vqtbl4q_u8(a, x);
        x = vsubq_u8(x, step);
        y = vqtbx4q_u8(y, b, x);
        x = vsubq_u8(x, step);
        y = vqtbx4q_u8(y, c, x);
        x = vsubq_u8(x, step);
        y = vqtbx4q_u8(y, d, x);
        vst1q_u8(v->dst + i, y);
    }
    for (; i < end; ++i) v->dst[i] = v->table[v->src[i]];
}

static OrtStatus *create(const OrtCustomOp *op, const OrtApi *api,
                         const OrtKernelInfo *info, void **kernel) {
    *kernel = (void *)api;
    return NULL;
}

static OrtStatus *compute(void *kernel, OrtKernelContext *ctx) {
    const OrtApi *api = kernel;
    const OrtValue *input, *table;
    OrtValue *output;
    TRY(api->KernelContext_GetInput(ctx, 0, &input));
    TRY(api->KernelContext_GetInput(ctx, 1, &table));
    OrtTensorTypeAndShapeInfo *info;
    TRY(api->GetTensorTypeAndShape(table, &info));
    size_t count;
    OrtStatus *error = api->GetTensorShapeElementCount(info, &count);
    api->ReleaseTensorTypeAndShapeInfo(info);
    if (error) return error;
    if (count != 256) return api->CreateStatus(ORT_INVALID_ARGUMENT, "Expected 256 lookup bytes");

    TRY(api->GetTensorTypeAndShape(input, &info));
    int64_t dims[4];
    size_t rank;
    error = api->GetDimensionsCount(info, &rank);
    if (!error && rank != 4) error = api->CreateStatus(ORT_INVALID_ARGUMENT, "Expected rank four");
    if (!error) error = api->GetDimensions(info, dims, rank);
    if (!error) error = api->GetTensorShapeElementCount(info, &count);
    api->ReleaseTensorTypeAndShapeInfo(info);
    if (error) return error;
    TRY(api->KernelContext_GetOutput(ctx, 0, dims, rank, &output));
    if (!count) return NULL;

    // ORT 1.22 exposes only GetTensorMutableData for ordinary CPU tensors.
    void *src, *tab, *dst;
    TRY(api->GetTensorMutableData((OrtValue *)input, &src));
    TRY(api->GetTensorMutableData((OrtValue *)table, &tab));
    TRY(api->GetTensorMutableData(output, &dst));
    Lookup work = {src, tab, dst, count};
    if (count > CHUNK)
        return api->KernelContext_ParallelFor(ctx, lookup, 1 + (count - 1) / CHUNK, 0, &work);
    lookup(&work, 0);
    return NULL;
}

static const char *name(const OrtCustomOp *op) { return "Lookup"; }
static const char *provider(const OrtCustomOp *op) { return NULL; }
static ONNXTensorElementDataType byte_type(const OrtCustomOp *op, size_t i) {
    return ONNX_TENSOR_ELEMENT_DATA_TYPE_UINT8;
}
static size_t inputs(const OrtCustomOp *op) { return 2; }
static size_t outputs(const OrtCustomOp *op) { return 1; }
static OrtCustomOpInputOutputCharacteristic required(const OrtCustomOp *op, size_t i) {
    return INPUT_OUTPUT_REQUIRED;
}
static OrtMemType memory(const OrtCustomOp *op, size_t i) { return OrtMemTypeDefault; }
static void destroy(void *kernel) {}

static const OrtCustomOp op = {
    .version = ORT_API_VERSION,
    .GetName = name, .GetExecutionProviderType = provider,
    .GetInputType = byte_type, .GetInputTypeCount = inputs,
    .GetOutputType = byte_type, .GetOutputTypeCount = outputs,
    .GetInputCharacteristic = required, .GetOutputCharacteristic = required,
    .GetInputMemoryType = memory, .KernelDestroy = destroy,
    .CreateKernelV2 = create, .KernelComputeV2 = compute,
};

// The two sessions share a domain. The host retains the library until
// every session referencing its callbacks has closed.
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static OrtCustomOpDomain *domain;
static const OrtApi *runtime;

__attribute__((visibility("default")))
OrtStatus *RegisterCustomOps(OrtSessionOptions *options, const OrtApiBase *base) {
    const OrtApi *api = base->GetApi(ORT_API_VERSION);
    pthread_mutex_lock(&lock);
    OrtStatus *error = NULL;
    if (!domain) {
        runtime = api;
        error = api->CreateCustomOpDomain("petit", &domain);
        if (!error) error = api->CustomOpDomain_Add(domain, &op);
        if (error && domain) {
            api->ReleaseCustomOpDomain(domain);
            domain = NULL;
        }
    }
    if (!error) error = api->AddCustomOpDomain(options, domain);
    pthread_mutex_unlock(&lock);
    return error;
}

__attribute__((destructor)) static void unload(void) {
    if (domain) runtime->ReleaseCustomOpDomain(domain);
}

