#include <jni.h>
#include <stdlib.h>
#include <string.h>

extern char *wenjian_mobile_start(const char *root, const char *assets);
extern void wenjian_mobile_free(char *value);

JNIEXPORT jbyteArray JNICALL Java_com_wenjian_rust_mobile_MainActivity_openLibrary(
    JNIEnv *env, jclass activity, jbyteArray root, jbyteArray assets
) {
    (void)activity;
    jsize root_size = (*env)->GetArrayLength(env, root);
    jsize assets_size = (*env)->GetArrayLength(env, assets);
    char *root_path = calloc((size_t)root_size + 1, 1);
    char *assets_path = calloc((size_t)assets_size + 1, 1);
    if (!root_path || !assets_path) {
        free(root_path);
        free(assets_path);
        return NULL;
    }
    (*env)->GetByteArrayRegion(env, root, 0, root_size, (jbyte *)root_path);
    (*env)->GetByteArrayRegion(env, assets, 0, assets_size, (jbyte *)assets_path);
    char *reply = (*env)->ExceptionCheck(env) ? NULL : wenjian_mobile_start(root_path, assets_path);
    free(root_path);
    free(assets_path);
    if (!reply) return NULL;
    jsize count = (jsize)strlen(reply);
    jbyteArray response = (*env)->NewByteArray(env, count);
    if (response) (*env)->SetByteArrayRegion(env, response, 0, count, (jbyte *)reply);
    wenjian_mobile_free(reply);
    return response;
}
