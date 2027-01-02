plugins { id("com.android.application") }

android {
    namespace = "shop.app"
    compileSdk = 36
    defaultConfig {
        applicationId = "shop.app"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "1.0"
    }
}

dependencies { testImplementation("junit:junit:4.13.2") }
