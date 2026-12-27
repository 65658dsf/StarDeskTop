#pragma once
char *sd_defaults(const char *folder);
char *sd_category(const char *filename);
char *sd_extract(const char *input, const char *dir);
void sd_release(char *value);
int sd_verify_update(const char *version, const char *filename, unsigned long long size, const char *digest, const char *signature);
char *sd_default_media(void);
char *sd_latest_directory(const char *listing);
int sd_claim_defaults(const char *folder, int updating);
