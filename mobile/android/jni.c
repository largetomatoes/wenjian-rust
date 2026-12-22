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

static JavaVM *machine;
static jclass credential_class;
static jmethodID access_credentials;

JNIEXPORT jint JNICALL JNI_OnLoad(JavaVM *vm, void *reserved) {
    (void)reserved;
    JNIEnv *env = NULL;
    if ((*vm)->GetEnv(vm,(void **)&env,JNI_VERSION_1_6)!=JNI_OK) return JNI_ERR;
    jclass local = (*env)->FindClass(env,"com/wenjian/rust/mobile/MainActivity");
    if (!local) return JNI_ERR;
    credential_class = (*env)->NewGlobalRef(env,local);
    if (!credential_class) return JNI_ERR;
    access_credentials = (*env)->GetStaticMethodID(env,credential_class,"credentials","(I[B)[B");
    if (!access_credentials) return JNI_ERR;
    machine=vm;
    return JNI_VERSION_1_6;
}

int wenjian_android_credentials(int op, unsigned char *data, size_t len) {
    if (!machine || len>8192) return -1;
    JNIEnv *env=NULL;
    jint status=(*machine)->GetEnv(machine,(void **)&env,JNI_VERSION_1_6);
    if (status==JNI_EDETACHED) {
        if ((*machine)->AttachCurrentThread(machine,&env,NULL)!=JNI_OK) return -1;
    } else if (status!=JNI_OK) return -1;
    int result=-1;
    jbyteArray reply=NULL;
    jbyteArray input=(*env)->NewByteArray(env,op==1?(jsize)len:0);
    if (!input) goto done;
    if (op==1) (*env)->SetByteArrayRegion(env,input,0,(jsize)len,(const jbyte*)data);
    if ((*env)->ExceptionCheck(env)) goto done;
    reply=(jbyteArray)(*env)->CallStaticObjectMethod(env,credential_class,access_credentials,op,input);
    if (!(*env)->ExceptionCheck(env) && reply) {
        jsize n=(*env)->GetArrayLength(env,reply);
        if (n>=0 && (size_t)n<=len) {
            if (n) (*env)->GetByteArrayRegion(env,reply,0,n,(jbyte*)data);
            result=n;
        }
    }
done:
    if ((*env)->ExceptionCheck(env)) { (*env)->ExceptionClear(env); result=-1; }
    if (input) (*env)->DeleteLocalRef(env,input);
    if (reply) (*env)->DeleteLocalRef(env,reply);
    if (status==JNI_EDETACHED) (*machine)->DetachCurrentThread(machine);
    return result;
}
